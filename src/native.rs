use super::*;
use rusqlite::OpenFlags;

// Match only a unique user installation. A plugin name alone cannot identify its version or path.
pub fn read(home: &Path, cat: &Catalog, days: u32) -> Result<HashMap<PathBuf, usage::Stat>> {
    let file = home.join(".skilldeck/codex-activations.sqlite3");
    let mut out = HashMap::new();
    if !file.is_file() {
        return Ok(out);
    }
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut index: HashMap<String, HashSet<PathBuf>> = HashMap::new();
    for e in &cat.entries {
        for (a, p) in &e.refs {
            if !matches!(cat.sources[*a].name.as_str(), "Codex" | "共享目录") {
                continue;
            }
            let alias = p
                .parent()
                .and_then(Path::file_name)
                .unwrap_or_default()
                .to_string_lossy();
            for name in [alias.as_ref(), e.name.as_str()] {
                index.entry(name.into()).or_default().insert(e.path.clone());
            }
        }
    }
    let now = Local::now();
    let mut stmt=db.prepare("SELECT name,conversation,turn,ts,modes FROM activation WHERE scope='user' AND plugin='' AND ts BETWEEN ? AND ?")?;
    let mut rows = stmt.query([now.timestamp() - 86400 * (days as i64 + 1), now.timestamp()])?;
    let mut turns = HashMap::new();
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let Some(set) = index.get(&name) else {
            continue;
        };
        if set.len() != 1 {
            continue;
        }
        let path = set.iter().next().unwrap().clone();
        let session: String = row.get(1)?;
        let turn: String = row.get(2)?;
        let ts: i64 = row.get(3)?;
        let mode: i32 = row.get(4)?;
        if !(1..=3).contains(&mode) {
            continue;
        }
        let entry = turns.entry((path, session, turn)).or_insert((ts, 0));
        entry.0 = entry.0.min(ts);
        entry.1 |= mode;
    }
    let mut seen = HashSet::new();
    for ((p, session, _), (ts, m)) in turns {
        let Some(t) = DateTime::from_timestamp(ts, 0) else {
            continue;
        };
        let age = (now.date_naive() - t.with_timezone(&Local).date_naive()).num_days();
        if !(0..days as i64).contains(&age) {
            continue;
        }
        let st = out.entry(p.clone()).or_insert_with(|| usage::Stat {
            daily: vec![0; days as usize],
            ..Default::default()
        });
        st.calls += 1;
        st.last = st.last.max(ts);
        st.daily[days as usize - 1 - age as usize] += 1;
        st.modes[m as usize - 1] += 1;
        if seen.insert((p, session)) {
            st.sessions += 1;
        }
    }
    Ok(out)
}

#[test]
fn unique_aliases_and_unknowns() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    for dir in [
        ".codex/skills/pdf",
        ".agents/skills/pdf",
        ".codex/skills/image",
        ".skilldeck",
    ] {
        let p = home.join(dir);
        fs::create_dir_all(&p)?;
        fs::write(p.join("SKILL.md"), "")?;
    }
    let db = Connection::open(home.join(".skilldeck/codex-activations.sqlite3"))?;
    db.execute_batch("CREATE TABLE activation(name,conversation,turn,ts,modes,scope,plugin);
 INSERT INTO activation VALUES('pdf','a','t',unixepoch(),1,'user',''),('image','a','u',unixepoch(),1,'repo',''),('image','a','v',unixepoch(),2,'user',''),('image','a','v',unixepoch(),1,'user',''),('image','a','w',unixepoch(),1,'user','');")?;
    let result = read(home, &catalog::scan(home, &[]), 7)?;
    assert_eq!(result.len(), 1);
    let s = result.values().next().unwrap();
    assert_eq!((s.calls, s.sessions, s.modes), (2, 1, [1, 0, 1]));
    Ok(())
}
