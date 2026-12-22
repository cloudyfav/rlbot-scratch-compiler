pub mod blocks;
pub mod runtime;

use anyhow::{Context, Result, ensure};
use blocks::*;
use rlbot_flat::{
    flat::*,
    planus::{Builder, ReadAsRoot},
};
use runtime::*;
use serde_json::Value as V;
use std::{
    env,
    io::{Read, Write},
    net::TcpStream,
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

include!("program.rs");

fn send(
    stream: &mut TcpStream,
    builder: &mut Builder,
    message: impl Into<InterfaceMessage>,
) -> Result<()> {
    builder.clear();
    let data = builder.finish(
        InterfacePacket {
            message: message.into(),
        },
        None,
    );
    let len = u16::try_from(data.len()).context("outgoing RLBot packet too large")?;
    let mut packet = Vec::with_capacity(data.len() + 2);
    packet.extend_from_slice(&len.to_be_bytes());
    packet.extend_from_slice(data);
    stream.write_all(&packet)?;
    Ok(())
}

fn read(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut header = [0; 2];
    stream.read_exact(&mut header)?;
    let len = u16::from_be_bytes(header) as usize;
    let mut data = vec![0; len];
    stream.read_exact(&mut data)?;
    Ok(data)
}

fn setting(name: &str, fallback: &str) -> String {
    env::var(name)
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

fn main() -> Result<()> {
    ensure!(
        env::args_os().len() == 1,
        "this bot takes no arguments. Select the SB3 and packet rate with rlbot-scratch-compiler at compile time"
    );
    let address = setting(
        "RLBOT_SERVER_ADDR",
        &format!(
            "{}:{}",
            setting("RLBOT_SERVER_IP", "127.0.0.1"),
            setting("RLBOT_SERVER_PORT", "23234")
        ),
    );
    let mut stream = TcpStream::connect(&address)
        .with_context(|| format!("connecting to RLBot at {address}"))?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut builder = Builder::new();
    send(
        &mut stream,
        &mut builder,
        ConnectionSettings {
            agent_id: setting("RLBOT_AGENT_ID", AGENT_ID),
            wants_ball_predictions: false,
            wants_comms: false,
            close_between_matches: true,
        },
    )?;

    let mut team = None;
    let mut field = false;
    let mut config = false;
    while team.is_none() || !field || !config {
        let bytes = read(&mut stream)?;
        if bytes.is_empty() {
            return Ok(());
        }
        match CorePacketRef::read_as_root(&bytes)?.message()? {
            CoreMessageRef::ControllableTeamInfo(info) => {
                team = Some(ControllableTeamInfo::try_from(info)?)
            }
            CoreMessageRef::FieldInfo(_) => field = true,
            CoreMessageRef::MatchConfiguration(_) => config = true,
            CoreMessageRef::DisconnectSignal(_) => return Ok(()),
            CoreMessageRef::PingRequest(p) => send(
                &mut stream,
                &mut builder,
                PingResponse {
                    cookie: p.cookie()?,
                },
            )?,
            _ => {}
        }
    }
    let team = team.unwrap();
    let player = team
        .controllables
        .first()
        .context("no car assigned, check agent_id in bot.toml")?;
    let mut bot = Bot::new(player.index, team.team);
    initialize(&mut bot);
    bot.event("flag");
    let mut reader = stream.try_clone()?;
    let (tx, rx) = mpsc::sync_channel(32);
    std::thread::spawn(move || {
        loop {
            let data = read(&mut reader);
            let done = data.as_ref().map_or(true, Vec::is_empty);
            if tx.send(data).is_err() || done {
                break;
            }
        }
    });

    let mut last: Option<u32> = None;
    let start = Instant::now();
    let mut next = None;
    let mut first = 0;
    loop {
        let now = Instant::now();
        bot.now = now.duration_since(start).as_secs_f64();
        let due = next.is_some_and(|deadline| now >= deadline);
        bot.frame(if due { 0 } else { first })?;
        for packet in bot.output.drain(..) {
            send(&mut stream, &mut builder, packet)?;
        }
        if bot.closed {
            return Ok(());
        }
        if bot
            .tasks
            .iter()
            .all(|task| task.waiting == Wait::Disconnect)
        {
            next = None;
        } else if next.is_none() || due {
            next = Some(now + Duration::from_secs_f64(1.0 / bot.hz));
        }

        first = 0;
        let bytes = if let Some(deadline) = next {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(data) => data?,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            rx.recv()??
        };
        if bytes.is_empty() {
            break;
        }
        first = bot.tasks.len();
        match CorePacketRef::read_as_root(&bytes)?.message()? {
            CoreMessageRef::DisconnectSignal(_) => break,
            CoreMessageRef::PingRequest(p) => send(
                &mut stream,
                &mut builder,
                PingResponse {
                    cookie: p.cookie()?,
                },
            )?,
            CoreMessageRef::GamePacket(game) => {
                let frame = game.match_info()?.frame_num()?;
                if last.is_some_and(|prev| frame >= prev && frame - prev < FRAME_STEP) {
                    continue;
                }
                last = Some(frame);
                bot.game = game.try_into()?;
                bot.event("tick");
            }
            _ => {}
        }
    }
    bot.closed = true;
    bot.frame(0)
}
