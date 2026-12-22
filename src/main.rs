mod compiler;
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};
use toml_edit::{DocumentMut, Item, Table, value};

const HELP: &str = "rlbot-scratch-compiler --sb3 FILE [--packetrate 30|60|120] [--out DIR] [--bob]

  --sb3 FILE          Select an RLBot v5 Scratch file (required)
  --packetrate HZ     Compile at 30, 60 or 120 Hz (default: 120)
  --out DIR           Output folder (default: dist/<name>)
  --bob               Export Rust source for Bob instead of a native package
  -h, --help          Show this help";

fn project(path: &Path) -> Result<String> {
    let reader = fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(reader).context("invalid SB3 archive")?;
    let mut data = Vec::new();
    const LIMIT: u64 = 32 * 1024 * 1024;
    zip.by_name("project.json")
        .context("missing project.json")?
        .take(LIMIT + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= LIMIT, "project.json exceeds 32 MiB");
    compiler::compile(&serde_json::from_slice(&data).context("invalid project.json")?)
}

fn write_project(dir: &Path, source: &str, hz: u32) -> Result<()> {
    fs::create_dir_all(dir.join("src"))?;
    for (name, contents) in [
        ("Cargo.toml", include_str!("../bot/Cargo.toml")),
        ("Cargo.lock", include_str!("../bot/Cargo.lock")),
        ("src/main.rs", include_str!("../bot/src/main.rs")),
        ("src/blocks.rs", include_str!("../bot/src/blocks.rs")),
        ("src/runtime.rs", include_str!("../bot/src/runtime.rs")),
    ] {
        fs::write(dir.join(name), contents)?;
    }
    fs::write(
        dir.join("src/program.rs"),
        format!("const FRAME_STEP:u32={};\n{source}", 120 / hz),
    )?;
    Ok(())
}

fn package(out: &Path, source: &str, hz: u32) -> Result<()> {
    let work = env::temp_dir().join(format!(
        "rlbot-scratch-compiler-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    fs::create_dir(&work)?;
    let result = (|| -> Result<()> {
        write_project(&work, source, hz)?;
        let target = env::current_dir()?.join("target/rlbot-scratch-compiler");
        let output = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .current_dir(&work)
            .args([
                "build",
                "--release",
                "--locked",
                "--message-format=json-render-diagnostics",
                "--target-dir",
            ])
            .arg(target)
            .stderr(std::process::Stdio::inherit())
            .output()
            .context("install Rust and ensure cargo is on PATH")?;
        ensure!(output.status.success(), "Cargo failed to build the bot");
        let exe = std::str::from_utf8(&output.stdout)?
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find_map(|m| {
                if m["target"]["name"] == "scratch-bot" {
                    m["executable"].as_str().map(PathBuf::from)
                } else {
                    None
                }
            })
            .context("missing executable")?;
        fs::create_dir_all(out)?;
        fs::copy(&exe, out.join(exe.file_name().unwrap()))
            .context("close the bot before replacing it")?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

struct BotFiles {
    config: DocumentMut,
    assets: Vec<(PathBuf, &'static str)>,
}

impl BotFiles {
    fn load(dir: &Path, stem: &str, id: &str, bob: bool) -> Result<Self> {
        let path = dir.join("bot.toml");
        let mut config = if path.try_exists()? {
            fs::read_to_string(&path)?.parse::<DocumentMut>()?
        } else {
            r#"[settings]

[details]
language = "Scratch"
tags = ["1v1"]
"#
            .parse::<DocumentMut>()?
        };
        let settings = config
            .entry("settings")
            .or_insert_with(|| Item::Table(Table::new()))
            .as_table_like_mut()
            .context("expected a [settings] table")?;
        if !settings.contains_key("name") {
            settings.insert("name", value(stem));
        }
        if !settings.contains_key("agent_id") {
            settings.insert(
                "agent_id",
                value(format!("local/{}", id.to_ascii_lowercase())),
            );
        }
        let (windows, linux) = if bob {
            (
                r".\target\release\scratch-bot.exe",
                "./target/release/scratch-bot",
            )
        } else {
            (r".\scratch-bot.exe", "./scratch-bot")
        };
        settings.insert("root_dir", value("."));
        settings.insert("run_command", value(windows));
        settings.insert("run_command_linux", value(linux));

        let mut assets = Vec::new();
        for (key, name) in [("loadout_file", "loadout.toml"), ("logo_file", "logo.png")] {
            let configured = settings
                .get(key)
                .map(|item| {
                    item.as_str()
                        .with_context(|| format!("settings.{key} must be a file path"))
                })
                .transpose()?
                .filter(|s| !s.trim().is_empty());
            let file = dir.join(configured.unwrap_or(name).replace('\\', "/"));
            if configured.is_none() && !file.try_exists()? {
                settings.remove(key);
                continue;
            }
            let source = file
                .canonicalize()
                .with_context(|| format!("cannot find {key} at {}", file.display()))?;
            ensure!(
                source.starts_with(dir) && source.is_file(),
                "{key} must point to a file inside the bot folder"
            );
            assets.push((source, name));
            if configured != Some(name) {
                settings.insert(key, value(name));
            }
        }
        Ok(Self { config, assets })
    }

    fn write(&self, out: &Path) -> Result<()> {
        let destination = out.canonicalize()?;
        for (file, name) in &self.assets {
            if *file == destination.join(name) {
                continue;
            }
            fs::copy(file, out.join(name))
                .with_context(|| format!("copying {}", file.display()))?;
        }
        fs::write(out.join("bot.toml"), self.config.to_string())?;
        Ok(())
    }
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let (mut input, mut output, mut rate) = (None, None, None);
    let mut bob = false;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--sb3") => {
                ensure!(input.is_none(), "duplicate --sb3");
                input = Some(PathBuf::from(args.next().context("--sb3 needs a file")?));
            }
            Some("--packetrate" | "--rate") => {
                ensure!(rate.is_none(), "duplicate rate");
                rate = Some(match args.next().as_deref().and_then(|s| s.to_str()) {
                    Some("30") => 30,
                    Some("60") => 60,
                    Some("120") => 120,
                    _ => bail!("--packetrate must be 30, 60 or 120"),
                });
            }
            Some("--out") => {
                ensure!(output.is_none(), "duplicate --out");
                output = Some(PathBuf::from(args.next().context("--out needs a folder")?));
            }
            Some("--bob") => bob = true,
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(());
            }
            _ => bail!("unknown option {flag:?}. Use --help"),
        }
    }
    let hz = rate.unwrap_or(120);
    let file = input.context("--sb3 FILE is required. Use --help for options")?;
    ensure!(
        file.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("sb3")),
        "expected an .sb3 file"
    );
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .context("invalid file name")?;
    let source = project(&file).with_context(|| format!("compiling {}", file.display()))?;
    let mut config_dir = env::current_dir()?
        .join(&file)
        .parent()
        .context("invalid bot folder")?
        .canonicalize()?;
    ensure!(
        !stem.chars().any(char::is_control),
        "control characters are not allowed in bot names"
    );
    let id = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let id = if id.is_empty() { "scratch-bot" } else { &id };
    let out = output.unwrap_or_else(|| {
        Path::new("dist").join(if bob {
            format!("{id}-bob")
        } else {
            id.to_string()
        })
    });
    ensure!(!out.as_os_str().is_empty(), "empty output path");
    let binary = out.join(format!("scratch-bot{}", env::consts::EXE_SUFFIX));
    let config = out.join("bot.toml");
    if out.try_exists()? && fs::read_dir(&out)?.next().is_some() {
        let previous = out.canonicalize()?;
        ensure!(
            !bob && previous != config_dir
                && config.is_file()
                && binary.is_file()
                && !["bot.toml", "loadout.toml", "logo.png"]
                    .iter()
                    .any(|name| out.join(name).is_symlink())
                && !binary.is_symlink()
                && fs::read_to_string(&config)?.contains("scratch-bot"),
            "choose a new output folder"
        );
        if !config_dir.join("bot.toml").try_exists()?
            && !config_dir.join("loadout.toml").try_exists()?
            && !config_dir.join("logo.png").try_exists()?
        {
            config_dir = previous;
        }
    }
    let files = BotFiles::load(&config_dir, stem, id, bob)
        .with_context(|| format!("reading bot settings in {}", config_dir.display()))?;
    let agent = files.config["settings"]["agent_id"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("settings.agent_id must be a nonempty string")?;
    let source = format!("const AGENT_ID: &str = {agent:?};\n{source}");
    if bob {
        write_project(&out, &source, hz)?;
        fs::write(
            out.join("bob.toml"),
            include_str!("../bot/bob.toml").replace("ScratchBot", &format!("Scratch-{id}")),
        )?;
        fs::copy(&file, out.join(file.file_name().unwrap()))?;
    } else {
        package(&out, &source, hz)?;
    }
    files.write(&out)?;
    println!("Built {stem} at {hz} Hz in {}", out.display());
    Ok(())
}
