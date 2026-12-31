use crate::catalog::Catalog;
use anyhow::{Result, ensure};
use chrono::{DateTime, Local};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Default)]
pub struct Stat {
    pub calls: u64,
    pub modes: [u64; 3],
    pub sessions: u64,
    pub hits: u64,
    pub last: i64,
    pub daily: Vec<u32>,
}

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS usage_scope(
            agent TEXT, path TEXT, PRIMARY KEY(agent,path));
         CREATE TABLE IF NOT EXISTS usage_cursor(
            log INTEGER PRIMARY KEY, pos INTEGER, session INTEGER, prefix INTEGER);
         CREATE TABLE IF NOT EXISTS usage_event(
            log INTEGER, agent TEXT, session INTEGER, ts INTEGER, path TEXT);
         CREATE INDEX IF NOT EXISTS usage_time ON usage_event(ts);
         CREATE INDEX IF NOT EXISTS usage_log ON usage_event(log);",
    )?;
    Ok(())
}

// Opaque, non-security identifiers keep arbitrary user-supplied strings out of SQLite.
fn key(value: impl Hash) -> i64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish() as i64
}

const CODEX: &str = "Codex";
const CLAUDE: &str = "Claude Code";
const MAX_LINE: u64 = 2 * 1024 * 1024;
const BUDGET: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Format {
    Codex,
    Claude,
    Custom,
}

type Lookup = HashMap<String, HashMap<String, Option<String>>>;

// Agents may log slash-separated paths even when Windows joined the
// installation directory with backslashes. Keep Unix names byte-for-byte.
fn lookup_alias(alias: &str) -> String {
    if cfg!(windows) {
        alias.replace('/', "\\")
    } else {
        alias.to_owned()
    }
}

fn lookup(catalog: &Catalog) -> Lookup {
    let mut by_agent = Lookup::new();
    for entry in &catalog.entries {
        let Some(target) = entry.path.to_str() else {
            continue;
        };
        for (id, link) in &entry.refs {
            let agent = match catalog.sources[*id].name.as_str() {
                "共享目录" => CODEX,
                name => name,
            };
            let paths = by_agent.entry(agent.to_owned()).or_default();
            for alias in [
                Some(target),
                link.to_str(),
                link.parent()
                    .and_then(Path::file_name)
                    .and_then(|x| x.to_str()),
            ]
            .into_iter()
            .flatten()
            {
                paths
                    .entry(lookup_alias(alias))
                    .and_modify(|v| {
                        if v.as_deref() != Some(target) {
                            *v = None
                        }
                    })
                    .or_insert_with(|| Some(target.to_owned()));
            }
        }
    }
    by_agent
}

// Parse only an explicit read request. Never search user messages or shell script bodies.
fn codex_read(payload: &Value) -> Option<String> {
    if payload["type"] != "function_call" {
        return None;
    }
    let args: Value = serde_json::from_str(payload["arguments"].as_str()?).ok()?;
    let path = match payload["name"].as_str()? {
        "read_file" => args["file_path"]
            .as_str()
            .or_else(|| args["path"].as_str())?,
        "exec_command" | "shell_command" => {
            let command = args["cmd"]
                .as_str()
                .or_else(|| args["command"].as_str())?
                .trim();
            let arg = command
                .strip_prefix("cat ")?
                .trim()
                .trim_start_matches("-- ");
            arg.strip_prefix('"')
                .and_then(|a| a.strip_suffix('"'))
                .or_else(|| arg.strip_prefix('\'').and_then(|a| a.strip_suffix('\'')))
                .unwrap_or(arg)
        }
        _ => return None,
    };
    (Path::new(path).file_name()? == "SKILL.md").then(|| path.to_owned())
}

struct Event<'a> {
    agent: &'a str,
    session: i64,
    ts: i64,
    calls: Vec<String>,
}

fn parse<'a>(format: Format, v: &'a Value, session: &mut i64) -> Option<Event<'a>> {
    let ts = v["timestamp"].as_i64().or_else(|| {
        DateTime::parse_from_rfc3339(v["timestamp"].as_str()?)
            .ok()
            .map(|dt| dt.timestamp())
    })?;
    let mut calls = Vec::new();
    let agent = match format {
        Format::Codex => {
            let p = &v["payload"];
            match v["type"].as_str()? {
                "session_meta" => *session = key(p["id"].as_str()?),
                "event_msg" if p["type"] == "user_message" => {}
                "response_item" if p["type"] == "message" && p["role"] == "user" => {}
                "response_item" => calls.push(codex_read(p)?),
                _ => return None,
            }
            CODEX
        }
        Format::Claude => {
            *session = key(v["sessionId"].as_str()?);
            match v["type"].as_str()? {
                "user" => {}
                "assistant" => {
                    for item in v["message"]["content"].as_array()? {
                        if item["type"] == "tool_use" && item["name"] == "Skill" {
                            calls.push(item["input"]["skill"].as_str()?.to_owned())
                        }
                    }
                    if calls.is_empty() {
                        return None;
                    }
                }
                _ => return None,
            }
            CLAUDE
        }
        Format::Custom => {
            let id = v["session"].as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            *session = key(id);
            if let Some(skill) = v.get("skill") {
                calls.push(skill.as_str()?.to_owned())
            }
            v["agent"].as_str()?
        }
    };
    Some(Event {
        agent,
        session: *session,
        ts,
        calls,
    })
}

fn collect(
    path: &Path,
    depth: u8,
    format: Format,
    logs: &mut Vec<(Format, PathBuf)>,
    warnings: &mut Vec<String>,
) {
    let children = match fs::read_dir(path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            warnings.push(format!("无法枚举日志目录 {}：{e}", path.display()));
            return;
        }
    };
    for child in children.flatten() {
        let Ok(ty) = child.file_type() else { continue };
        let p = child.path();
        if ty.is_dir() && depth > 0 {
            collect(&p, depth - 1, format, logs, warnings)
        } else if ty.is_file() && p.extension().is_some_and(|e| e == "jsonl") {
            logs.push((format, p))
        }
    }
}

// A log's events and cursor advance together. Rebuild only that log if rotated.
fn import_file(
    db: &mut Connection,
    home: &Path,
    path: &Path,
    format: Format,
    index: &Lookup,
    budget: &mut u64,
    bad: &mut usize,
) -> Result<()> {
    let log = key(path);
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut prefix = [0; 512];
    let n = size.min(prefix.len() as u64) as usize;
    file.read_exact(&mut prefix[..n])?;
    let fingerprint = |pos: u64| key(&prefix[..n.min(pos as usize)]);
    let previous: Option<(u64, i64, i64)> = db
        .query_row(
            "SELECT pos,session,prefix FROM usage_cursor WHERE log=?",
            [log],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let valid = previous.filter(|&(pos, _, hash)| pos <= size && hash == fingerprint(pos));
    let (mut pos, mut session, _) = valid.unwrap_or((0, log, 0));
    if pos == size && (valid.is_some() || previous.is_none()) {
        return Ok(());
    }
    file.seek(SeekFrom::Start(pos))?;
    let mut reader = BufReader::new(file.take(size - pos));
    let tx = db.transaction()?;
    if valid.is_none() && previous.is_some() {
        tx.execute("DELETE FROM usage_event WHERE log=?", [log])?;
    }
    let mut insert =
        tx.prepare_cached("INSERT INTO usage_event(log,agent,session,ts,path) VALUES(?,?,?,?,?)")?;
    let mut line = Vec::new();
    while *budget > 0 {
        line.clear();
        let count = reader
            .by_ref()
            .take(MAX_LINE)
            .read_until(b'\n', &mut line)? as u64;
        if count == 0 {
            break;
        }
        *budget = budget.saturating_sub(count);
        pos += count;
        if !line.ends_with(b"\n") && count == MAX_LINE {
            let tail = reader.skip_until(b'\n')? as u64;
            pos += tail;
            *budget = budget.saturating_sub(tail);
            *bad += 1;
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            // An append in progress must be retried on the next scan.
            if !line.ends_with(b"\n") {
                pos -= count;
                break;
            }
            if !line.iter().all(u8::is_ascii_whitespace) {
                *bad += 1
            }
            continue;
        };
        let Some(event) = parse(format, &v, &mut session) else {
            if matches!(format, Format::Custom) {
                *bad += 1
            }
            continue;
        };
        let Some(paths) = index.get(event.agent) else {
            if matches!(format, Format::Custom) {
                *bad += 1
            }
            continue;
        };
        if event.calls.is_empty() {
            insert.execute(params![
                log,
                event.agent,
                event.session,
                event.ts,
                Option::<String>::None
            ])?;
        }
        for raw in event.calls {
            let raw = lookup_alias(&raw);
            let alias = if let Some(relative) =
                raw.strip_prefix(if cfg!(windows) { "~\\" } else { "~/" })
            {
                home.join(relative).to_string_lossy().into_owned()
            } else {
                raw
            };
            if let Some(Some(canonical)) = paths.get(&alias) {
                insert.execute(params![
                    log,
                    event.agent,
                    event.session,
                    event.ts,
                    canonical
                ])?;
            } else if matches!(format, Format::Custom) {
                *bad += 1
            }
        }
    }
    drop(insert);
    tx.execute(
        "INSERT OR REPLACE INTO usage_cursor(log,pos,session,prefix) VALUES(?,?,?,?)",
        params![log, pos, session, fingerprint(pos)],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn ingest(db: &mut Connection, home: &Path, catalog: &Catalog) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    let index = lookup(catalog);
    let tx = db.transaction()?;
    tx.execute("DELETE FROM usage_scope", [])?;
    let mut add_scope = tx.prepare("INSERT OR IGNORE INTO usage_scope(agent,path) VALUES(?,?)")?;
    for (agent, paths) in &index {
        for path in paths.values().flatten() {
            add_scope.execute(params![agent, path])?;
        }
    }
    drop(add_scope);
    tx.commit()?;
    let mut logs = Vec::new();
    let custom = home.join(".skilldeck/events.jsonl");
    if custom.is_file() {
        logs.push((Format::Custom, custom))
    }
    collect(
        &home.join(".codex/sessions"),
        3,
        Format::Codex,
        &mut logs,
        &mut warnings,
    );
    collect(
        &home.join(".claude/projects"),
        1,
        Format::Claude,
        &mut logs,
        &mut warnings,
    );
    logs.sort_by_cached_key(|(_, p)| {
        std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok())
    });
    let mut budget = BUDGET;
    let mut bad = 0;
    for (format, path) in logs {
        if budget == 0 {
            break;
        }
        if let Err(e) = import_file(db, home, &path, format, &index, &mut budget, &mut bad) {
            warnings.push(format!("导入 {} 失败：{e}", path.display()))
        }
    }
    if budget == 0 {
        warnings.push("已达到本次日志读取上限，统计可能不完整。再次扫描可继续导入。".into())
    }
    if bad != 0 {
        warnings.push(format!(
            "跳过 {bad} 条过大、格式异常或来源不匹配的日志记录。"
        ))
    }
    Ok(warnings)
}

pub fn stats(db: &Connection, days: u32) -> Result<HashMap<PathBuf, Stat>> {
    ensure!((1..=366).contains(&days), "统计天数应在 1 到 366 之间");
    let now = Local::now();
    let today = now.date_naive();
    let mut samples = HashMap::new();
    let mut totals: HashMap<String, HashSet<i64>> = HashMap::new();
    let mut hits: HashMap<PathBuf, HashSet<(String, i64)>> = HashMap::new();
    let mut query = db.prepare(
        "SELECT e.agent, e.session, e.ts, s.path FROM usage_event e
         LEFT JOIN usage_scope s ON s.agent=e.agent AND s.path=e.path
         WHERE e.ts BETWEEN ? AND ?",
    )?;
    let mut events = query.query(params![
        now.timestamp() - i64::from(days + 1) * 86400,
        now.timestamp()
    ])?;
    while let Some(row) = events.next()? {
        let agent: String = row.get(0)?;
        let session: i64 = row.get(1)?;
        let ts: i64 = row.get(2)?;
        let Some(time) = DateTime::from_timestamp(ts, 0) else {
            continue;
        };
        let age = (today - time.with_timezone(&Local).date_naive()).num_days();
        if !(0..i64::from(days)).contains(&age) {
            continue;
        }
        totals.entry(agent.clone()).or_default().insert(session);
        if let Some(name) = row.get::<_, Option<String>>(3)? {
            let path = PathBuf::from(name);
            let sample = samples.entry(path.clone()).or_insert_with(|| Stat {
                daily: vec![0; days as usize],
                ..Stat::default()
            });
            sample.calls += 1;
            sample.last = sample.last.max(ts);
            sample.daily[(i64::from(days) - age - 1) as usize] += 1;
            if hits.entry(path).or_default().insert((agent, session)) {
                sample.hits += 1
            }
        }
    }
    let mut scope = db.prepare("SELECT agent,path FROM usage_scope")?;
    let mut rows = scope.query([])?;
    while let Some(row) = rows.next()? {
        let agent: String = row.get(0)?;
        if let Some(sessions) = totals.get(&agent) {
            let path = PathBuf::from(row.get::<_, String>(1)?);
            samples
                .entry(path)
                .or_insert_with(|| Stat {
                    daily: vec![0; days as usize],
                    ..Stat::default()
                })
                .sessions += sessions.len() as u64;
        }
    }
    samples.retain(|_, s| s.sessions > 0);
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::scan;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn mixed_separators_follow_the_host_platform() {
        assert_eq!(
            lookup_alias(r"C:\Users\test/.codex/skills\demo/SKILL.md"),
            if cfg!(windows) {
                r"C:\Users\test\.codex\skills\demo\SKILL.md"
            } else {
                r"C:\Users\test/.codex/skills\demo/SKILL.md"
            }
        );
    }

    fn skill(home: &Path, agent: &str, name: &str) -> PathBuf {
        let dir = home.join(agent).join("skills").join(name);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        fs::write(&path, "fixture").unwrap();
        path.canonicalize().unwrap()
    }

    #[test]
    fn shared_sessions_and_absent_data_are_distinct() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let pdf = skill(home, ".workbuddy", "pdf");
        let idle = skill(home, ".workbuddy", "idle");
        let qoder = skill(home, ".qoder", "pdf");
        let catalog = scan(home, &[]);
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let folder = home.join(".skilldeck");
        fs::create_dir_all(&folder)?;
        let mut file = File::create(folder.join("events.jsonl"))?;
        let ts = Local::now().timestamp();
        let call = json!({"agent":"WorkBuddy","session":"one","timestamp":ts,"skill":"pdf"});
        writeln!(file, "{call}")?;
        writeln!(file, "{call}")?;
        writeln!(
            file,
            "{}",
            json!({"agent":"WorkBuddy","session":"two","timestamp":ts})
        )?;
        writeln!(
            file,
            "{}",
            json!({"agent":"WorkBuddy","session":"old","timestamp":ts-30*86400,"skill":"pdf"})
        )?;
        write!(file, "{{\"agent\":")?;
        for _ in 0..2 {
            assert!(ingest(&mut db, home, &catalog)?.is_empty());
        }
        let stats7 = stats(&db, 7)?;
        assert!(!stats7.contains_key(&qoder));
        let a = &stats7[&pdf];
        assert_eq!((a.calls, a.hits, a.sessions, a.last), (2, 1, 2, ts));
        assert_eq!(a.daily, [0, 0, 0, 0, 0, 0, 2]);
        assert_eq!((stats7[&idle].calls, stats7[&idle].sessions), (0, 2));
        writeln!(
            file,
            "\"WorkBuddy\",\"session\":\"two\",\"timestamp\":{ts},\"skill\":\"pdf\"}}"
        )?;
        ingest(&mut db, home, &catalog)?;
        let updated = &stats(&db, 7)?[&pdf];
        assert_eq!((updated.calls, updated.hits, updated.sessions), (3, 2, 2));
        assert_eq!(stats(&db, 90)?[&pdf].calls, 4);
        file.set_len(0)?;
        ingest(&mut db, home, &catalog)?;
        assert!(stats(&db, 7)?.is_empty());
        Ok(())
    }

    #[test]
    fn only_structured_read_requests_count() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let codex = skill(home, ".codex", "code");
        let claude = skill(home, ".claude", "code");
        let catalog = scan(home, &[]);
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let timestamp = Local::now().to_rfc3339();
        let mut v = json!({"timestamp":timestamp,"type":"response_item","payload":{"type":"function_call","name":"exec_command"}});
        let dir = home.join(".codex/sessions/2026/01/02");
        fs::create_dir_all(&dir)?;
        let mut file = File::create(dir.join("rollout-test.jsonl"))?;
        writeln!(
            file,
            "{}",
            json!({"timestamp":timestamp,"type":"session_meta","payload":{"id":"one"}})
        )?;
        for cmd in [
            "echo cat ~/.codex/skills/code/SKILL.md",
            "cat ~/.codex/skills/code/SKILL.md | head",
            "cat ~/.codex/skills/code/SKILL.md",
        ] {
            v["payload"]["arguments"] = json!(json!({"cmd":cmd}).to_string());
            writeln!(file, "{v}")?;
        }
        let dir = home.join(".claude/projects/fixture");
        fs::create_dir_all(&dir)?;
        let mut file = File::create(dir.join("fixture.jsonl"))?;
        writeln!(
            file,
            "{}",
            json!({"timestamp":timestamp,"type":"user","sessionId":"one","message":{"content":"Skill code"}})
        )?;
        writeln!(
            file,
            "{}",
            json!({"timestamp":timestamp,"type":"assistant","sessionId":"two","message":{"content":[{"type":"tool_use","name":"Skill","input":{"skill":"code"}}]}})
        )?;
        ingest(&mut db, home, &catalog)?;
        let stats = stats(&db, 7)?;
        assert_eq!((stats[&codex].sessions, stats[&codex].calls), (1, 1));
        assert_eq!((stats[&claude].sessions, stats[&claude].calls), (2, 1));
        Ok(())
    }
}
