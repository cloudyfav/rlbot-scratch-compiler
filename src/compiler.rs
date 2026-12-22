use anyhow::{Context, Result, bail, ensure};
use serde_json::Value as V;
use std::collections::{HashMap, HashSet};

const PREFIX: &str = "rlbotv5pluginv0_";

fn supported(op: &str) -> bool {
    const CORE: &str = "
        event_whenflagclicked control_if_else control_if operator_gt
        operator_lt operator_equals operator_add operator_subtract
        operator_multiply operator_divide operator_random operator_and
        operator_or operator_not operator_join operator_letter_of
        operator_length operator_contains operator_mod operator_round
        operator_mathop data_variable data_setvariableto data_changevariableby
        data_listcontents data_addtolist data_deleteoflist data_deletealloflist
        data_insertatlist data_replaceitemoflist data_itemoflist data_itemnumoflist
        data_lengthoflist data_listcontainsitem procedures_definition procedures_prototype
        procedures_call argument_reporter_string_number argument_reporter_boolean control_repeat
        event_whenbroadcastreceived event_broadcast event_broadcastandwait control_wait
        control_wait_until control_repeat_until control_forever control_while
        control_stop sensing_timer sensing_resettimer";
    const EXT: &str = "
        connect initComplete onTick sendController
        waitDisconnect setFramerate setThrottle setSteer
        setPitch setYaw setRoll setJump
        setBoost setHandbrake getComponent getComponentRotator
        vectorAdd vectorSub vectorScale vectorDot
        vectorCross vectorMagnitude vectorNormalize vectorDistance
        gamePacketPlayersCount gamePacketBallsCount gamePacketBoostPadsCount gamePacketBallLocation
        gamePacketBallRotation gamePacketBallVelocity gamePacketBallAngularVelocity gamePacketBallShapeType
        gamePacketBallShapeDim gamePacketPlayerPosition gamePacketPlayerRotation gamePacketPlayerVelocity
        gamePacketPlayerAngularVelocity gamePacketPlayerHitbox gamePacketPlayerHitboxOffset gamePacketPlayerDodgeDir
        gamePacketPlayerLatestTouchLocation gamePacketPlayerLatestTouchNormal gamePacketBoolean gamePacketPlayerNumber
        gamePacketPlayerString gamePacketPlayerIndexTeammate gamePacketPlayerIndexOpponent gamePacketPlayerIndexOurs
        matchInfoNumber matchInfoString teamScore boostPadTimer
        trueValue falseValue";
    match op.strip_prefix(PREFIX) {
        Some(code) if code.starts_with("menu_") => true,
        Some(code) => EXT.split_whitespace().any(|s| s == code),
        None => op == "event_broadcast_menu" || CORE.split_whitespace().any(|s| s == op),
    }
}
fn roots(op: &str) -> bool {
    matches!(
        op,
        "event_whenflagclicked" | "rlbotv5pluginv0_onTick" | "event_whenbroadcastreceived"
    )
}
fn active(input: &V) -> &V {
    if input[1].is_null() {
        &input[2]
    } else {
        &input[1]
    }
}
fn definitions(t: &V) -> Result<HashMap<String, String>> {
    let blocks = t["blocks"].as_object().context("missing blocks")?;
    let mut m = HashMap::new();
    for (id, b) in blocks {
        if b["opcode"] == "procedures_definition" {
            let proto = active(&b["inputs"]["custom_block"])
                .as_str()
                .context("bad procedure prototype")?;
            let name = t["blocks"][proto]["mutation"]["proccode"]
                .as_str()
                .context("missing proccode")?;
            ensure!(
                m.insert(name.into(), id.clone()).is_none(),
                "ambiguous procedure {name}"
            );
        }
    }
    Ok(m)
}
fn reachable(t: &V, defs: &HashMap<String, String>) -> Result<HashSet<String>> {
    let blocks = t["blocks"].as_object().context("invalid blocks")?;
    ensure!(blocks.len() < 100_000, "too many blocks");

    let mut visiting = HashSet::new();
    let mut seen = HashSet::new();
    let mut pending = Vec::new();
    for (id, b) in blocks {
        if let Some(op) = b.get("opcode").and_then(V::as_str) {
            if roots(op)
                || (b["topLevel"] == true && (op.contains("when") || op.starts_with("event_")))
            {
                pending.push((id.clone(), false));
            }
        }
    }
    let mut calls = HashSet::new();
    let mut parents = HashSet::new();
    loop {
        while let Some((id, done)) = pending.pop() {
            if done {
                visiting.remove(&id);
                seen.insert(id);
                continue;
            }
            if seen.contains(&id) {
                continue;
            }
            ensure!(visiting.insert(id.clone()), "cycle through block {id}");
            ensure!(visiting.len() < 1024, "block path too deep at {id}");
            let b = blocks
                .get(&id)
                .with_context(|| format!("dangling block {id}"))?;
            let op = b["opcode"]
                .as_str()
                .with_context(|| format!("missing opcode {id}"))?;
            ensure!(supported(op), "unsupported {op} at block {id}");
            pending.push((id.clone(), true));
            if op == "procedures_call" {
                let name = b["mutation"]["proccode"]
                    .as_str()
                    .context("missing procedure")?;
                calls.insert(
                    defs.get(name)
                        .with_context(|| format!("unknown procedure {name}"))?
                        .clone(),
                );
            }
            if let Some(next) = b["next"].as_str() {
                pending.push((next.into(), false))
            }
            if let Some(inputs) = b["inputs"].as_object() {
                for (k, v) in inputs {
                    ensure!(
                        matches!(v[0].as_u64(), Some(1..=3)),
                        "bad input {k} in {id}"
                    );
                    let a = active(v);
                    if let Some(key) = a.as_str() {
                        ensure!(
                            parents.insert(key.to_owned()),
                            "multiple inputs reference block {key}"
                        );
                        pending.push((key.into(), false))
                    } else if !a.is_array() && !a.is_null() {
                        bail!("invalid input {k} in {id}")
                    }
                }
            }
        }
        let more: Vec<_> = calls.difference(&seen).cloned().collect();
        if more.is_empty() {
            break;
        }
        pending.extend(more.into_iter().map(|k| (k, false)));
    }
    Ok(seen)
}
struct Target<'a> {
    definitions: HashMap<String, String>,
    t: &'a V,
    ids: HashMap<String, usize>,
    index: usize,
    stage: &'a V,
}
impl Target<'_> {
    fn slot(&self, which: &str, id: &V) -> Result<String> {
        let id = id.as_str().context("missing variable or list ID")?;
        if self.t["isStage"] != true && self.t[which].get(id).is_some() {
            Ok(format!("{}:{id}", self.index))
        } else {
            ensure!(
                self.stage[which].get(id).is_some(),
                "undefined {which} {id}"
            );
            Ok(format!("g:{id}"))
        }
    }
    fn pc(&self, id: &V) -> usize {
        id.as_str()
            .and_then(|k| self.ids.get(k))
            .copied()
            .unwrap_or(0)
    }
    fn value(&self, value: &V, depth: usize) -> Result<String> {
        ensure!(depth < 128, "expression too deep");
        if let Some(key) = value.as_str() {
            let block = &self.t["blocks"][key];
            let raw = block["opcode"].as_str().context("missing expression")?;
            let op = raw.strip_prefix(PREFIX).unwrap_or(raw);
            if op.starts_with("menu_") || op == "event_broadcast_menu" {
                let field = block["fields"]
                    .as_object()
                    .and_then(|f| f.values().next())
                    .context("empty menu")?;
                return Ok(literal(&field[0]));
            }
            if op.starts_with("argument_reporter_") {
                let name = block["fields"]["VALUE"][0]
                    .as_str()
                    .context("missing argument")?;
                return Ok(format!(
                    "t.calls.last().map(|(_,args)|arg(args,{name:?}).clone()).unwrap_or(V::Null)"
                ));
            }
            if op == "data_variable" {
                let slot = self.slot("variables", &block["fields"]["VARIABLE"][1])?;
                return Ok(format!("b.data[{slot:?}].clone()"));
            }
            if op.starts_with("data_") {
                let slot = self.slot("lists", &block["fields"]["LIST"][1])?;
                let args = self.args(block, depth + 1)?;
                return Ok(format!("list_report(b,{op:?},&b.data[{slot:?}],{args})"));
            }
            let args = self.args(block, depth + 1)?;
            Ok(format!("report(b,{op:?},{args})"))
        } else {
            if value[0] == 12 || value[0] == 13 {
                let key = self.slot(
                    if value[0] == 12 { "variables" } else { "lists" },
                    &value[2],
                )?;
                return Ok(if value[0] == 12 {
                    format!("b.data[{key:?}].clone()")
                } else {
                    format!("contents(&b.data[{key:?}])")
                });
            }
            ensure!(
                value.is_null() || matches!(value[0].as_u64(), Some(4..=11)),
                "unsupported input {value}"
            );
            Ok(literal(&value[1]))
        }
    }
    fn args(&self, block: &V, d: usize) -> Result<String> {
        let mut args = vec![];
        if let Some(inputs) = block["inputs"].as_object() {
            for (k, v) in inputs {
                if k.starts_with("SUBSTACK") {
                    continue;
                }
                args.push(format!("({k:?},{})", self.value(active(v), d)?));
            }
        }
        if let Some(fields) = block["fields"].as_object() {
            for (k, v) in fields {
                if matches!(k.as_str(), "VARIABLE" | "LIST") {
                    continue;
                }
                args.push(format!("({k:?},{})", literal(&v[0])));
            }
        }
        Ok(format!("vec![{}]", args.join(",")))
    }
    fn command(&self, block: &V) -> Result<Option<String>> {
        let raw = block["opcode"].as_str().context("missing opcode")?;
        let op = raw.strip_prefix(PREFIX).unwrap_or(raw);
        let sub = |name: &str| self.pc(active(&block["inputs"][name]));
        let code = match op {
            "event_whenflagclicked"
            | "onTick"
            | "connect"
            | "event_whenbroadcastreceived"
            | "procedures_definition" => {
                return Ok(Some(format!("t.pc={};", self.pc(&block["next"]))));
            }
            "initComplete" => "b.ready();".into(),
            "waitDisconnect" => "t.waiting=Wait::Disconnect;".into(),
            "sendController" => "b.send();".into(),
            "setBoost" | "setJump" | "setHandbrake" | "setThrottle" | "setSteer" | "setRoll"
            | "setPitch" | "setYaw" => {
                let cast = if matches!(op, "setBoost" | "setJump" | "setHandbrake") {
                    "js_bool"
                } else {
                    "axis"
                };
                let field = op[3..].to_lowercase();
                let value = self.value(active(&block["inputs"]["VALUE"]), 0)?;
                let next = self.pc(&block["next"]);
                return Ok(Some(format!(
                    "b.control.{field}={cast}(&{value});t.pc={next};"
                )));
            }
            "control_if" | "control_if_else" => format!(
                "t.branch(if truth(arg(&_a,\"CONDITION\")){{{}}}else{{{}}});",
                sub("SUBSTACK"),
                sub("SUBSTACK2")
            ),
            "data_setvariableto"
            | "data_changevariableby"
            | "data_addtolist"
            | "data_deleteoflist"
            | "data_insertatlist"
            | "data_replaceitemoflist"
            | "data_deletealloflist" => {
                let var = block["fields"].get("VARIABLE").is_some();
                let slot = self.slot(
                    if var { "variables" } else { "lists" },
                    &block["fields"][if var { "VARIABLE" } else { "LIST" }][1],
                )?;
                format!("b.data_op({op:?},{slot:?},&_a);")
            }
            "control_repeat" => {
                let body = sub("SUBSTACK");
                format!(
                    r#"let key=(label,t.calls.len());let n=t.loops.entry(key).or_insert_with(||(number(arg(&_a,"TIMES"))+0.5).floor()as i64);
 if *n>0{{*n-=1;t.pc=label;if {body}!=0{{t.backedges.push(t.stack.len()+1);t.branch({body});}}else{{t.waiting=Wait::Frame;}}}}else{{t.loops.remove(&key);}}"#
                )
            }
            "procedures_call" => {
                let defs = &self.definitions;
                let def = &self.t["blocks"][&defs[block["mutation"]["proccode"]
                    .as_str()
                    .context("missing procedure")?]];
                let proto =
                    &self.t["blocks"][active(&def["inputs"]["custom_block"]).as_str().unwrap()];
                let ids: Vec<String> = serde_json::from_str(
                    proto["mutation"]["argumentids"].as_str().unwrap_or("[]"),
                )?;
                let names: Vec<String> = serde_json::from_str(
                    proto["mutation"]["argumentnames"].as_str().unwrap_or("[]"),
                )?;
                let defaults: Vec<V> = serde_json::from_str(
                    proto["mutation"]["argumentdefaults"]
                        .as_str()
                        .unwrap_or("[]"),
                )?;
                ensure!(ids.len() == names.len(), "inconsistent procedure arguments");
                let mut values = vec![];
                for (i, (id, name)) in ids.iter().zip(names).enumerate() {
                    let default = literal(defaults.get(i).unwrap_or(&V::Null));
                    values.push(format!("({name:?},if arg(&_a,{id:?}).is_null(){{{default}}}else{{arg(&_a,{id:?}).clone()}})"));
                }
                let entry = self.pc(&def["next"]);
                let warp = proto["mutation"]["warp"] == true || proto["mutation"]["warp"] == "true";
                format!(
                    "ensure!(t.calls.len()<1024, \"recursion limit\");t.warps.push({warp});t.stack.push(t.pc);t.calls.push((t.stack.len(),vec![{}]));t.pc={entry};",
                    values.join(",")
                )
            }
            "event_broadcast" | "event_broadcastandwait" => format!(
                "b.broadcast(t,&text(arg(&_a,\"BROADCAST_INPUT\")),{});",
                op == "event_broadcastandwait"
            ),
            "control_wait" => {
                r#"t.deadline=b.now+number(arg(&_a,"DURATION")).max(0.);t.waiting=Wait::Frame;"#
                    .into()
            }
            "control_wait_until" => {
                r#"if !truth(arg(&_a,"CONDITION")){t.pc=label;t.waiting=Wait::Frame;}"#.into()
            }
            "control_repeat_until" | "control_forever" | "control_while" => {
                let guard = match op {
                    "control_forever" => "true",
                    "control_while" => r#"truth(arg(&_a,"CONDITION"))"#,
                    _ => r#"!truth(arg(&_a,"CONDITION"))"#,
                };
                let body = sub("SUBSTACK");
                format!(
                    "if {guard}{{t.pc=label;if {body}!=0{{t.backedges.push(t.stack.len()+1);t.branch({body});}}else{{t.waiting=Wait::Frame;}}}}"
                )
            }
            "sensing_resettimer" => "b.timer=b.now;".into(),
            "control_stop" => match block["fields"]["STOP_OPTION"][0].as_str() {
                Some("all") => "b.stopped=true;".into(),
                Some("this script") => "t.stack.clear();t.pc=0;".into(),
                _ => bail!("unsupported stop option"),
            },
            "setFramerate" => r#"b.hz=number(arg(&_a,"VALUE")).clamp(1.,1000.);"#.into(),
            _ => return Ok(None),
        };

        let next = self.pc(&block["next"]);
        let args = self.args(block, 0)?;
        Ok(Some(format!("let _a:Args={args};t.pc={next};{code}")))
    }
}
fn literal(v: &V) -> String {
    if let Some(s) = v.as_str() {
        return format!("V::from({s:?})");
    }
    if v.is_number() {
        return format!("V::from({:?}f64)", v.as_f64().unwrap());
    }
    if let Some(b) = v.as_bool() {
        return format!("V::from({b})");
    }
    if v.is_null() {
        return "V::Null".into();
    }
    format!("serde_json::from_str::<V>({:?}).unwrap()", v.to_string())
}
pub fn compile(project: &V) -> Result<String> {
    let targets = project["targets"].as_array().context("missing targets")?;
    let mut stages = targets.iter().filter(|t| t["isStage"] == true);
    let stage = stages.next().context("missing stage")?;
    ensure!(stages.next().is_none(), "multiple stages");
    let mut arms = String::new();
    let mut init = String::new();
    let mut count = 0usize;
    let mut hats = HashSet::new();
    let mut has_init = false;
    for (index, t) in targets.iter().enumerate() {
        let definitions = definitions(t)?;
        let live = reachable(t, &definitions).with_context(|| format!("target {}", t["name"]))?;
        let mut ids = HashMap::new();
        let blocks = t["blocks"].as_object().context("missing blocks")?;
        for key in blocks.keys().filter(|key| live.contains(*key)) {
            count += 1;
            ids.insert(key.clone(), count);
        }
        let target = Target {
            definitions,
            t,
            ids,
            index,
            stage,
        };
        for group in ["variables", "lists"] {
            if let Some(items) = t[group].as_object() {
                for (k, a) in items {
                    let slot = target.slot(group, &V::from(k.as_str()))?;
                    ensure!(group != "lists" || a[1].is_array(), "invalid list {k}");
                    init += &format!("b.data.insert({slot:?},{});\n", literal(&a[1]));
                }
            }
        }
        for (k, block) in blocks {
            let Some(&n) = target.ids.get(k) else {
                continue;
            };
            let op = block["opcode"].as_str().context("missing opcode")?;

            has_init |= op == "rlbotv5pluginv0_initComplete";
            if op == "event_whenbroadcastreceived" {
                let msg = block["fields"]["BROADCAST_OPTION"][0]
                    .as_str()
                    .context("missing message")?
                    .to_lowercase();
                let msg = format!("msg:{msg}");
                init += &format!("b.hats.push(({msg:?},{n}));\n");
            }
            let kind = match op {
                "event_whenflagclicked" => "flag",
                "rlbotv5pluginv0_onTick" => "tick",
                _ => "",
            };
            if !kind.is_empty() {
                hats.insert(kind);
                init += &format!("b.hats.push(({kind:?},{n}));\n");
            }
            if let Some(code) = target
                .command(block)
                .with_context(|| format!("{} / {k} / {op}", t["name"]))?
            {
                arms += &format!("{n}=>{{{code}}},\n");
            }
        }
    }
    if !hats.contains("tick") || !hats.contains("flag") {
        bail!("expected a green flag and a game tick script")
    }
    ensure!(has_init, "missing RLBot send InitComplete block");
    Ok(format!(
        r#"
fn initialize(b: &mut Bot) {{
    {init}
}}
fn advance(b: &mut Bot, t: &mut Task) -> Result<()> {{
    let label = t.pc;
    match label {{
        {arms}
        _ => anyhow::bail!("invalid resume point {{label}}")
    }}
    Ok(())
}}
"#
    ))
}
