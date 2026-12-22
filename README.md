# rlbot-scratch-compiler

`rlbot-scratch-compiler` translates Scratch bots into Rust and builds standalone executables for RLBot v5. The compiled bot can be ran without Scratch, TurboWarp, a bridge, or Rust.


## Compile a bot

Install [Rust and Cargo](https://rustup.rs/), then download the compiler from **Releases** and extract it into your bot folder. Open a terminal there and replace `bot.sb3` with the path to your Scratch (.sb3) file.

**Windows**
```powershell
./rlbot-scratch-compiler.exe --sb3 bot.sb3 --packetrate 120
```

**Linux**
```bash
./rlbot-scratch-compiler --sb3 bot.sb3 --packetrate 120
```

Add `dist/bot/bot.toml` to RLBot v5. To share the bot, distribute the entire `dist/bot/` folder.

- Choose **30**, **60**, or **120 Hz** at compile time. The default is **120 Hz**. Rebuild to change the packetrate.
- Use `--out DIR` to choose another output folder.

Both build modes read `bot.toml` beside your project, preserve the bot's metadata, update the launch commands, and copy `loadout.toml` and `logo.png` when present.

## Package with Bob

With [Bob](https://github.com/RLBot/bob) installed and Docker running, export to a fresh folder and build for Windows and Linux.

**Windows**
```powershell
./rlbot-scratch-compiler.exe --sb3 bob.sb3 --packetrate 120 --bob
cd dist/bot-bob
bob build bob.toml
```

**Linux**
```bash
./rlbot-scratch-compiler --sb3 bob.sb3 --packetrate 120 --bob
cd dist/bot-bob
bob build bob.toml
```
