#!/usr/bin/env python3
"""Deterministic VaultLite benchmark for Bases and repeated search.

Generates a temporary synthetic vault, starts the chosen binary on a free
localhost port, waits for readiness, and reports persistent-connection
latencies. No repo files are written and config/backup dirs are isolated.
"""

import argparse
import http.client
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time


def generate_vault(root, notes):
    folders = {}
    for index in range(notes):
        folder_name = f"folder-{index % 20:02d}"
        folder = folders.get(folder_name)
        if folder is None:
            folder = os.path.join(root, folder_name)
            os.makedirs(folder, exist_ok=True)
            folders[folder_name] = folder
        status = ("active", "active", "active", "paused", "done")[index % 5]
        body = (
            f"# Note {index:04d}\n\n"
            "Paragraph one about meeting notes and project planning. "
            "A second sentence keeps the body realistic and searchable.\n\n"
            f"Paragraph two links [[note_{index + 1:04d}]] and mentions meeting again.\n\n"
            "- [ ] follow up on meeting\n- [x] archive notes\n- [ ] review project\n\n"
            "`inline #tag` and a fenced block:\n\n```\nmeeting notes #fake\n- [ ] fake task\n```\n"
        )
        content = (
            "---\n"
            f"title: Note {index:04d}\n"
            f"status: {status}\n"
            f"priority: {index % 5 + 1}\n"
            f"tags: [project, team-{index % 8}]\n"
            "---\n"
            + body
        )
        with open(os.path.join(folder, f"note_{index:04d}.md"), "w", encoding="utf-8") as handle:
            handle.write(content)
    with open(os.path.join(root, "simple.base"), "w", encoding="utf-8") as handle:
        handle.write(
            "views:\n  - type: table\n    name: All notes\n"
            "    order: [file.name, file.path, file.ext, file.size]\n    limit: 200\n"
        )
    with open(os.path.join(root, "rich.base"), "w", encoding="utf-8") as handle:
        handle.write(
            "filters:\n  and:\n    - file.ext == \"md\"\n"
            "formulas:\n  rank: priority * 100 + priority\n"
            "  label: title + \" (\" + status + \")\"\n"
            "  flagged: if(priority >= 4, \"high\", \"normal\")\n"
            "views:\n  - type: table\n    name: Rich\n"
            "    filters: 'note.status == \"active\" && file.hasTag(\"project\")'\n"
            "    order: [file.name, formula.rank, formula.label, formula.flagged, file.tags]\n"
            "    sort:\n      - property: formula.rank\n        direction: DESC\n    limit: 200\n"
        )


class Server:
    def __init__(self, binary, vault, workdir):
        self.binary = binary
        self.vault = vault
        self.workdir = workdir
        self.process = None
        self.url = None
        self.port = None

    def __enter__(self):
        env = os.environ.copy()
        config = os.path.join(self.workdir, "config")
        os.makedirs(config, exist_ok=True)
        env.update(
            {
                "VAULTLITE_CONFIG_DIR": config,
                "VAULTLITE_COMMANDS_FILE": os.path.join(config, "commands.conf"),
                "VAULTLITE_BACKUP_DIR": os.path.join(self.workdir, "backups"),
                "VAULTLITE_WATCH_MS": "3600000",
            }
        )
        self.process = subprocess.Popen(
            [self.binary, "--vault", self.vault, "--port", "0", "--no-open"],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            env=env,
        )
        line = self.process.stdout.readline()
        while line and "http://127.0.0.1:" not in line:
            line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("server exited before printing URL")
        self.url = line[line.index("http://127.0.0.1:") :].split()[0].rstrip("/")
        self.port = int(self.url.rsplit(":", 1)[1])
        deadline = time.time() + 30
        while time.time() < deadline:
            status, _, body = self.request("GET", "/revision")
            if status == 200 and b'"ready":true' in body:
                return self
            time.sleep(0.01)
        raise RuntimeError("server did not become ready")

    def __exit__(self, *_):
        if self.process is not None:
            self.process.terminate()
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.process.kill()

    def request(self, method, path):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)
        started = time.perf_counter()
        connection.request(method, path)
        response = connection.getresponse()
        body = response.read()
        elapsed = (time.perf_counter() - started) * 1000.0
        status = response.status
        connection.close()
        return status, elapsed, body


def measure(server, path, runs, warmups=1):
    for _ in range(warmups):
        status, _, _ = server.request("GET", path)
        if status != 200:
            raise RuntimeError(f"warmup {path} returned {status}")
    samples = []
    for _ in range(runs):
        status, elapsed, _ = server.request("GET", path)
        if status != 200:
            raise RuntimeError(f"{path} returned {status}")
        samples.append(elapsed)
    return {
        "samples_ms": samples,
        "median_ms": round(statistics.median(samples), 3),
        "min_ms": round(min(samples), 3),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default="target/release/vaultlite")
    parser.add_argument("--notes", type=int, default=1500)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--vault", help="use an existing synthetic vault")
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--json")
    args = parser.parse_args()

    binary = os.path.abspath(args.binary)
    if not os.path.exists(binary):
        raise SystemExit(f"binary not found: {binary}")
    workdir = tempfile.mkdtemp(prefix="vaultlite-bench-")
    vault = args.vault or os.path.join(workdir, "vault")
    try:
        if not args.vault:
            os.makedirs(vault, exist_ok=True)
            generate_vault(vault, args.notes)
        with Server(binary, vault, workdir) as server:
            cold_simple = server.request("GET", "/fragment/base/simple%2Ebase")
            if cold_simple[0] != 200:
                raise RuntimeError(f"cold simple base returned {cold_simple[0]}")
            result = {
                "binary": binary,
                "notes": args.notes,
                "runs": args.runs,
                "cold_simple_ms": round(cold_simple[1], 3),
                "warm_simple": measure(server, "/fragment/base/simple%2Ebase", args.runs),
                "warm_rich": measure(server, "/fragment/base/rich%2Ebase", args.runs),
                "search_repeated": measure(
                    server, "/search?q=meeting%20meeting%20meeting%20meeting%20meeting", args.runs
                ),
            }
        print(json.dumps(result, indent=2))
        if args.json:
            with open(args.json, "w", encoding="utf-8") as handle:
                json.dump(result, handle, indent=2)
    finally:
        if not args.keep:
            shutil.rmtree(workdir, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
