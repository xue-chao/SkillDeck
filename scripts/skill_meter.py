#!/usr/bin/env python3
"""Optional local Codex CLI skill meter. No global configuration or SkillDeck DB edits."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import sqlite3
import subprocess
import sys
import threading
from collections import Counter, defaultdict
from contextlib import closing
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer

MAX_REQUEST = 8 * 1024 * 1024
EVENT = "codex.skill_invocation"
MODES = {"explicit": 1, "implicit": 2}


def open_meter(path):
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    db = sqlite3.connect(path, timeout=5)
    db.execute("""CREATE TABLE IF NOT EXISTS activation(
        conversation TEXT, turn TEXT, name TEXT, scope TEXT, plugin TEXT,
        ts INTEGER NOT NULL, modes INTEGER NOT NULL,
        PRIMARY KEY(conversation, turn, name, scope, plugin))""")
    return db


def ident(value):
    return hashlib.sha256(value.encode()).hexdigest()


def parse_record(record):
    # Keep only skill metadata. Never persist raw OTLP, user ids, prompts or tool data.
    attrs = {a["key"]: a["value"].get("stringValue") for a in record.get("attributes", [])}
    if (attrs.get("event.name") or record.get("eventName")) != EVENT:
        return None
    conversation = attrs["conversation.id"]
    turn = attrs["turn.id"]
    name = attrs["skill.name"]
    scope = attrs.get("skill.scope") or "?"
    plugin = attrs.get("skill.plugin_id") or ""
    for field in (conversation, turn, name, scope, plugin or "-"):
        if not isinstance(field, str) or not field.strip() or len(field) > 512 or not field.isprintable():
            raise ValueError("invalid metadata")
    mode = MODES[attrs["skill.invocation_type"]]
    if record.get("timeUnixNano") and int(record["timeUnixNano"]) > 0:
        ts = int(record["timeUnixNano"]) // 1_000_000_000
    else:
        time = datetime.fromisoformat(attrs["event.timestamp"].replace("Z", "+00:00"))
        if time.tzinfo is None:
            raise ValueError("missing timezone")
        ts = int(time.timestamp())
    if ts <= 0 or ts > int(datetime.now(timezone.utc).timestamp()) + 300:
        raise ValueError("invalid timestamp")
    return ident(conversation), ident(turn), name, scope, plugin, ts, mode


def ingest(db, envelope):
    parsed, bad, seen = [], 0, 0
    for resource in envelope["resourceLogs"]:
        for group in resource["scopeLogs"]:
            for record in group["logRecords"]:
                seen += 1
                try:
                    item = parse_record(record)
                except (KeyError, TypeError, ValueError, OverflowError, AttributeError):
                    bad += 1
                    continue
                if item:
                    parsed.append(item)
    with db:
        db.executemany("""INSERT INTO activation VALUES(?,?,?,?,?,?,?)
            ON CONFLICT(conversation,turn,name,scope,plugin) DO UPDATE
            SET modes=activation.modes | excluded.modes, ts=MIN(activation.ts,excluded.ts)""", parsed)
    return Counter(records=seen, skill_records=len(parsed), invalid=bad)


def report(db, days):
    now = datetime.now()
    start = (now - timedelta(days=days-1)).replace(hour=0, minute=0, second=0, microsecond=0)
    rows = db.execute("""SELECT name,scope,plugin,COUNT(*),SUM(modes=2),SUM(modes=1),
        SUM(modes=3),COUNT(DISTINCT conversation),MAX(ts) FROM activation
        WHERE ts BETWEEN ? AND ? GROUP BY name,scope,plugin ORDER BY COUNT(*) DESC,name""",
        (int(start.timestamp()), int(now.timestamp()))).fetchall()
    print(f"Codex CLI · 近 {days} 天 · 仅统计本工具收到的技能触发轮次")
    if not rows:
        print("暂无可确认的技能事件。未覆盖的技能用量未知。")
        return
    print("技能 [范围 / 插件]\t触发轮次\t仅隐式\t仅显式\t两者都有\t会话数\t最近触发")
    for name, scope, plugin, count, implicit, explicit, both, sessions, ts in rows:
        print(f"{name} [{scope} / {plugin or '-'}]\t{count}\t{implicit}\t{explicit}\t{both}\t{sessions}\t"
              + datetime.fromtimestamp(ts).strftime("%m-%d %H:%M"))
    print("隐式为 Codex 的判定，可能来自读取命令。不能据此证明执行成功。")


def score(path):
    # One labeled opportunity per task and skill. Only independently verified negatives count.
    groups = defaultdict(Counter)
    seen = set()
    with path.open(encoding="utf-8-sig", newline="") as fp:
        for number, row in enumerate(csv.DictReader(fp), 2):
            task, skill, expected, outcome = (str(row.get(k) or "").strip() for k in
                                               ("task", "skill", "expected", "outcome"))
            if not task or not skill or (task, skill) in seen or expected not in {"yes", "no"} or \
                    outcome not in {"auto", "none", "manual", "unknown"}:
                raise ValueError(f"CSV 第 {number} 行无效或重复，请核对标签。")
            seen.add((task, skill))
            result = outcome
            if outcome == "auto":
                result = "TP" if expected == "yes" else "FP"
            elif outcome == "none":
                result = "FN" if expected == "yes" else "TN"
            groups[skill][result] += 1
    if not groups:
        raise ValueError("没有已标注的任务")
    return groups


def ratio(a, total):
    return f"{a}/{total} ({a/total:.1%})" if total else "未知"


def print_scores(groups):
    for skill, c in groups.items():
        tp, fp, fn, tn = [c[k] for k in ("TP", "FP", "FN", "TN")]
        print(f"{skill}  自动召回率 {ratio(tp, tp+fn)}  精确率 {ratio(tp, tp+fp)}  "
              f"误触发率 {ratio(fp, fp+tn)}  手动排除 {c['manual']}  未知排除 {c['unknown']}")


class Receiver(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        if self.path != self.server.route:
            return self.send_error(404)
        try:
            n = int(self.headers.get("Content-Length", "-1"))
            if n < 0 or n > MAX_REQUEST or self.headers.get_content_type() != "application/json":
                self.server.counts["errors"] += 1
                return self.send_error(400)
            payload = json.loads(self.rfile.read(n))
            with closing(open_meter(self.server.dbpath)) as db:
                self.server.counts.update(ingest(db, payload))
        except (ValueError, TypeError, AttributeError, KeyError, RecursionError, OSError):
            self.server.counts["errors"] += 1
            return self.send_error(400)
        except sqlite3.Error:
            self.server.counts["errors"] += 1
            return self.send_error(503)
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"{}")


class Loopback(HTTPServer):
    def get_request(self):
        sock, addr = super().get_request()
        sock.settimeout(5)
        return sock, addr

    def handle_error(self, request, client_address):
        self.counts["errors"] += 1


def options(port, route):
    endpoint = f"http://127.0.0.1:{port}{route}"
    return [
        "-c", 'otel.exporter={otlp-http={endpoint="' + endpoint + '",protocol="json"}}',
        "-c", "otel.log_user_prompt=false", "-c", "otel.log_agent_responses=false",
        "-c", "otel.log_guardian_assessments=false",
    ]


def launch(dbpath):
    codex = shutil.which("codex")
    if not codex:
        raise ValueError("请先安装 Codex CLI，并在终端中确认 codex 可运行。")
    counts = Counter()
    with Loopback(("127.0.0.1", 0), Receiver) as server:
        server.dbpath = dbpath
        server.counts = counts
        server.route = "/" + secrets.token_hex(24) + "/v1/logs"
        args = options(server.server_port, server.route)
        env = os.environ.copy()
        for key in ("NO_PROXY", "no_proxy"):
            env[key] = ",".join(filter(None, (env.get(key), "127.0.0.1")))
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        print("本次 Codex CLI 会话的日志导出指向本机，仅保存技能事件摘要。退出后显示统计。", flush=True)
        try:
            result = subprocess.run([codex, *args], env=env)
        finally:
            server.shutdown()
            worker.join()
    if not counts["records"]:
        print("未收到可解析的日志，采集状态未知。请检查客户端版本和导出策略。")
    elif not counts["skill_records"]:
        print("收到遥测，但没有可识别的技能事件。无法证明未调用。")
    if counts["invalid"] or counts["errors"]:
        print(f"数据可能不完整，异常记录 {counts['invalid']} 条，接收异常 {counts['errors']} 次。")
    return result.returncode


def main():
    parser = argparse.ArgumentParser(description="Codex CLI 本地技能统计与独立标注召回率计算")
    sub = parser.add_subparsers(dest="mode", required=True)
    sub.add_parser("start", help="启动本次受统计的 Codex 交互会话")
    show = sub.add_parser("report", help="仅查看本工具保存的触发轮次")
    show.add_argument("--days", type=int, choices=(7, 30, 90), default=30)
    labels = sub.add_parser("score", help="使用人工独立标注的 CSV 计算召回率和精确率")
    labels.add_argument("csv", type=Path)
    args = parser.parse_args()
    if args.mode == "score":
        print_scores(score(args.csv))
        return 0
    dbpath = Path.home() / ".skilldeck" / "codex-activations.sqlite3"
    if args.mode == "report" and not dbpath.exists():
        print("还没有采集记录。历史数据未知。")
        return 0
    if os.name == "posix":
        old = os.umask(0o077)
    try:
        with closing(open_meter(dbpath)):
            pass
    finally:
        if os.name == "posix":
            os.umask(old)
    code = launch(dbpath) if args.mode == "start" else 0
    with closing(open_meter(dbpath)) as db:
        report(db, getattr(args, "days", 30))
    return code


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, sqlite3.Error, ValueError, csv.Error) as exc:
        sys.exit(str(exc))
