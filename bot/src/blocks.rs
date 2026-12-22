use crate::runtime::*;
use rlbot_flat::flat::{CollisionShape, PlayerInfo, Rotator, Vector3};
use serde_json::Value as V;

fn scratch_math(op: &str, n: f64) -> f64 {
    match op {
        "abs" => n.abs(),
        "floor" => n.floor(),
        "ceiling" => n.ceil(),
        "sqrt" => n.sqrt(),
        "sin" => (n.to_radians().sin() * 1e10).round() / 1e10,
        "cos" => (n.to_radians().cos() * 1e10).round() / 1e10,
        "tan" => n.to_radians().tan(),
        "asin" => n.asin().to_degrees(),
        "acos" => n.acos().to_degrees(),
        "atan" => n.atan().to_degrees(),
        "ln" => n.ln(),
        "log" => n.log10(),
        "e ^" => n.exp(),
        "10 ^" => 10f64.powf(n),
        _ => 0.,
    }
}

pub fn report(b: &Bot, op: &str, a: Args) -> V {
    let x = |n: &str| arg(&a, n);

    match op {
        "operator_gt" => V::from(compare(x("OPERAND1"), x("OPERAND2")) > 0),
        "operator_lt" => V::from(compare(x("OPERAND1"), x("OPERAND2")) < 0),
        "operator_equals" => V::from(compare(x("OPERAND1"), x("OPERAND2")) == 0),
        "operator_add" => V::from(number(x("NUM1")) + number(x("NUM2"))),
        "operator_subtract" => V::from(number(x("NUM1")) - number(x("NUM2"))),
        "operator_multiply" => V::from(number(x("NUM1")) * number(x("NUM2"))),
        "operator_divide" => V::from(number(x("NUM1")) / number(x("NUM2"))),
        "operator_mod" => {
            let l = number(x("NUM1"));
            let r = number(x("NUM2"));
            V::from(l - (l / r).floor() * r)
        }
        "operator_round" => V::from((number(x("NUM")) + 0.5).floor()),
        "operator_mathop" => V::from(scratch_math(&text(x("OPERATOR")), number(x("NUM")))),
        "operator_random" => {
            let p = number(x("FROM"));
            let q = number(x("TO"));
            let (l, h) = (p.min(q), p.max(q));
            V::from(if l.fract() == 0. && h.fract() == 0. {
                l + (b.random() * (h - l + 1.)).floor()
            } else {
                l + b.random() * (h - l)
            })
        }
        "operator_not" => V::from(!truth(x("OPERAND"))),
        "operator_and" => V::from(truth(x("OPERAND1")) && truth(x("OPERAND2"))),
        "operator_or" => V::from(truth(x("OPERAND1")) || truth(x("OPERAND2"))),
        "operator_length" => V::from(text(x("STRING")).encode_utf16().count()),
        "operator_join" => V::from(text(x("STRING1")) + &text(x("STRING2"))),
        "operator_letter_of" => V::from(
            (number(x("LETTER")) as usize)
                .checked_sub(1)
                .and_then(|i| text(x("STRING")).chars().nth(i))
                .map(|c| c.to_string())
                .unwrap_or_default(),
        ),
        "operator_contains" => V::from(
            text(x("STRING1"))
                .to_lowercase()
                .contains(&text(x("STRING2")).to_lowercase()),
        ),
        "sensing_timer" => V::from(b.now - b.timer),
        _ => extension(b, op, &a),
    }
}
pub fn list_report(b: &Bot, op: &str, list: &V, a: Args) -> V {
    let values = list.as_array().unwrap();
    let find = || values.iter().position(|v| compare(v, arg(&a, "ITEM")) == 0);
    match op {
        "data_listcontents" => contents(list),
        "data_lengthoflist" => V::from(values.len()),
        "data_itemoflist" => {
            let n = arg(&a, "INDEX");
            let rand = if matches!(text(n).as_str(), "random" | "any") {
                b.random()
            } else {
                0.
            };
            list_index(n, values.len(), rand)
                .map(|i| values[i].clone())
                .unwrap_or_else(|| V::from(""))
        }
        "data_itemnumoflist" => V::from(find().map(|i| i + 1).unwrap_or(0)),
        "data_listcontainsitem" => V::from(find().is_some()),
        _ => V::Null,
    }
}
fn parse(s: &V, kind: &str) -> std::result::Result<[f64; 3], V> {
    let raw = text(s);
    let v: V = serde_json::from_str(&raw).map_err(|e| V::from(format!("ERR: SyntaxError: {e}")))?;
    if v.as_array().is_none_or(|a| a.len() != 3) {
        return Err(V::from(format!("ERR: Error: Invalid {kind} string: {v}")));
    }
    Ok([number(&v[0]), number(&v[1]), number(&v[2])])
}
fn pack(a: [f64; 3]) -> V {
    V::from(format!(
        "[{}]",
        a.map(|x| if x == 0. {
            "0".into()
        } else if x.is_finite() {
            x.to_string()
        } else {
            "null".into()
        })
        .join(",")
    ))
}
fn vector(op: &str, args: &Args) -> std::result::Result<V, V> {
    let x = |n: &str| arg(args, n);
    if matches!(op, "getComponent" | "getComponentRotator") {
        let (v, keys) = if op == "getComponent" {
            (parse(x("VECTOR"), "vector")?, ["x", "y", "z"])
        } else {
            (parse(x("ROTATOR"), "rotator")?, ["pitch", "yaw", "roll"])
        };
        return Ok(keys
            .iter()
            .position(|k| *k == x("COMPONENT"))
            .map(|i| V::from(v[i]))
            .unwrap_or_default());
    }
    let a = parse(x("A"), "vector")?;
    let norm = |a: [f64; 3]| a[0].hypot(a[1]).hypot(a[2]);
    if op == "vectorScale" {
        return Ok(pack(a.map(|n| n * number(x("S")))));
    }
    if op == "vectorMagnitude" {
        return Ok(V::from(norm(a)));
    }
    if op == "vectorNormalize" {
        let d = norm(a);
        return Ok(pack(if d == 0. { [0.; 3] } else { a.map(|n| n / d) }));
    }
    let b = parse(x("B"), "vector")?;
    let diff = std::array::from_fn(|i| a[i] - b[i]);
    Ok(match op {
        "vectorSub" => pack(diff),
        "vectorAdd" => pack(std::array::from_fn(|i| a[i] + b[i])),
        "vectorDistance" => V::from(norm(diff)),
        "vectorDot" => V::from((0..3).map(|i| a[i] * b[i]).sum::<f64>()),
        "vectorCross" => pack(std::array::from_fn(|i| {
            a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]
        })),
        _ => unreachable!(),
    })
}

fn xyz(v: &Vector3) -> V {
    pack([v.x.into(), v.y.into(), v.z.into()])
}

fn rot(v: &Rotator) -> V {
    pack([v.pitch.into(), v.yaw.into(), v.roll.into()])
}

fn player_number(p: &PlayerInfo, field: &str) -> V {
    match field {
        "score" => p.score_info.score.into(),
        "goals" => p.score_info.goals.into(),
        "own_goals" => p.score_info.own_goals.into(),
        "assists" => p.score_info.assists.into(),
        "saves" => p.score_info.saves.into(),
        "shots" => p.score_info.shots.into(),
        "demolitions" => p.score_info.demolitions.into(),
        "last_input_throttle" => p.last_input.throttle.into(),
        "last_input_steer" => p.last_input.steer.into(),
        "last_input_pitch" => p.last_input.pitch.into(),
        "last_input_yaw" => p.last_input.yaw.into(),
        "last_input_roll" => p.last_input.roll.into(),
        "team" => p.team.into(),
        "boost" => p.boost.into(),
        "player_id" => p.player_id.into(),
        "dodge_timeout" => p.dodge_timeout.into(),
        "demolished_timeout" => p.demolished_timeout.into(),
        "dodge_elapsed" => p.dodge_elapsed.into(),

        "latest_touch_game_seconds" => p
            .latest_touch
            .as_ref()
            .map_or(0.0, |t| t.game_seconds)
            .into(),
        "latest_touch_ball_index" => p
            .latest_touch
            .as_ref()
            .map_or(V::from(-1), |t| t.ball_index.into()),
        _ => V::from(0),
    }
}
fn extension(b: &Bot, op: &str, a: &Args) -> V {
    if op.starts_with("vector") || op.starts_with("getComponent") {
        return vector(op, a).unwrap_or_else(|e| e);
    }
    let field = arg(a, "FIELD").as_str().unwrap_or("");
    let dim = arg(a, "DIM").as_str().unwrap_or("");
    let i = if arg(a, "INDEX").is_null() {
        0
    } else {
        text(arg(a, "INDEX")).parse::<usize>().unwrap_or(usize::MAX)
    };
    let g = &b.game;
    let m = &g.match_info;
    let ball = g.balls.get(i);
    let p = g.players.get(i);
    let nil = || V::from("null");
    let zero = || V::from(0);
    let from_box = |shape: &rlbot_flat::flat::BoxShape| {
        V::from(match dim {
            "width" => shape.width,
            "length" => shape.length,
            "height" => shape.height,
            _ => 0.,
        })
    };
    match op {
        "trueValue" => true.into(),
        "falseValue" => false.into(),
        "gamePacketPlayersCount" => g.players.len().into(),
        "gamePacketBallsCount" => g.balls.len().into(),
        "gamePacketBoostPadsCount" => g.boost_pads.len().into(),
        "gamePacketBallLocation" => ball.map_or_else(nil, |a| xyz(&a.physics.location)),
        "gamePacketBallVelocity" => ball.map_or_else(nil, |a| xyz(&a.physics.velocity)),
        "gamePacketBallAngularVelocity" => {
            ball.map_or_else(nil, |a| xyz(&a.physics.angular_velocity))
        }
        "gamePacketBallRotation" => ball.map_or_else(nil, |a| rot(&a.physics.rotation)),
        "gamePacketBallShapeType" => ball.map_or_else(nil, |a| {
            V::from(match &a.shape {
                CollisionShape::SphereShape(_) => "sphere",
                CollisionShape::BoxShape(_) => "box",
                CollisionShape::CylinderShape(_) => "cylinder",
            })
        }),
        "gamePacketBallShapeDim" => ball.map_or_else(zero, |a| match &a.shape {
            CollisionShape::BoxShape(s) => from_box(s),
            CollisionShape::SphereShape(s) if dim == "diameter" => s.diameter.into(),
            CollisionShape::CylinderShape(s) if dim == "diameter" => s.diameter.into(),
            CollisionShape::CylinderShape(s) if dim == "height" => s.height.into(),
            _ => zero(),
        }),
        "gamePacketPlayerPosition" => p.map_or_else(nil, |p| xyz(&p.physics.location)),
        "gamePacketPlayerRotation" => p.map_or_else(nil, |p| rot(&p.physics.rotation)),
        "gamePacketPlayerVelocity" => p.map_or_else(nil, |p| xyz(&p.physics.velocity)),
        "gamePacketPlayerAngularVelocity" => {
            p.map_or_else(nil, |p| xyz(&p.physics.angular_velocity))
        }
        "gamePacketPlayerHitbox" => p.map_or_else(zero, |p| from_box(&p.hitbox)),
        "gamePacketPlayerHitboxOffset" => p.map_or_else(nil, |p| xyz(&p.hitbox_offset)),
        "gamePacketPlayerDodgeDir" => p.map_or_else(nil, |p| {
            pack([p.dodge_dir.x.into(), p.dodge_dir.y.into(), 0.])
        }),
        "gamePacketPlayerLatestTouchLocation" => p
            .and_then(|p| p.latest_touch.as_ref())
            .map_or_else(nil, |t| xyz(&t.location)),
        "gamePacketPlayerLatestTouchNormal" => p
            .and_then(|p| p.latest_touch.as_ref())
            .map_or_else(nil, |t| xyz(&t.normal)),
        "gamePacketPlayerNumber" => p.map_or_else(zero, |p| player_number(p, field)),
        "gamePacketPlayerString" => p.map_or_else(nil, |p| match field {
            "name" => p.name.clone().into(),
            "air_state" => format!("{:?}", p.air_state).into(),
            _ => nil(),
        }),
        "gamePacketBoolean" => V::from(match field {
            "match_is_overtime" => m.is_overtime,
            "match_is_unlimited_time" => m.is_unlimited_time,
            "boost_pad_active" => g.boost_pads.get(i).is_some_and(|p| p.is_active),
            _ => p.is_some_and(|p| match field {
                "player_has_jumped" => p.has_jumped,
                "player_has_double_jumped" => p.has_double_jumped,
                "player_has_dodged" => p.has_dodged,
                "player_is_supersonic" => p.is_supersonic,
                "player_is_bot" => p.is_bot,
                "player_last_input_jump" => p.last_input.jump,
                "player_last_input_boost" => p.last_input.boost,
                "player_last_input_handbrake" => p.last_input.handbrake,
                "player_last_input_use_item" => p.last_input.use_item,

                _ => false,
            }),
        }),
        "gamePacketPlayerIndexOurs" => b.index.into(),
        "gamePacketPlayerIndexTeammate" | "gamePacketPlayerIndexOpponent" => {
            let same = op.ends_with("Teammate");
            g.players
                .iter()
                .enumerate()
                .filter(|(_, p)| (p.team == b.team) == same)
                .nth(i)
                .map_or_else(nil, |(j, _)| j.into())
        }
        "matchInfoNumber" => match field {
            "seconds_elapsed" => m.seconds_elapsed.into(),
            "game_time_remaining" => m.game_time_remaining.into(),
            "world_gravity_z" => m.world_gravity_z.into(),
            "game_speed" => m.game_speed.into(),
            "last_spectated" => m.last_spectated.into(),
            "frame_num" => m.frame_num.into(),

            _ => zero(),
        },
        "matchInfoString" => format!("{:?}", m.match_phase).into(),
        "teamScore" => g.teams.get(i).map_or_else(zero, |t| t.score.into()),
        "boostPadTimer" => g.boost_pads.get(i).map_or_else(zero, |p| p.timer.into()),
        _ => V::Null,
    }
}
