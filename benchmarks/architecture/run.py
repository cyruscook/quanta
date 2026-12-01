#!/usr/bin/env python3
"""Replay fixed Quanta CLI or MCP requests and record timing and exactness evidence."""

import argparse
from collections import defaultdict
import gzip
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import select
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

import workloads

TIMEOUT_SECONDS = 300
MEMORY_CACHE_BYTES = 512 * 2**20
DISK_CACHE_BYTES = 2 * 2**30
WORKING_MEMORY_BYTES = 4 * 2**30


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True)


def normalize(value, paths):
    if isinstance(value, dict):
        return {key: normalize(item, paths) for key, item in value.items()}
    if isinstance(value, list):
        return [normalize(item, paths) for item in value]
    if isinstance(value, str):
        for path, replacement in paths.items():
            if value == str(path):
                return replacement
            if value.startswith(f"{path}/"):
                return replacement + value[len(str(path)):]
    return value


def receipt_digest(value):
    return hashlib.sha256(canonical(value).encode()).hexdigest()


def comparable_receipt(command, receipt):
    if command in {"open", "describe"}:
        # In 3.4 originals were linked and 4.0 imports them. Compare semantic
        # identity and revision provenance independently of document layout.
        return {
            "source_identity": receipt["source"]["identity"],
            "head": receipt["head"],
            "revision": receipt["revision"],
            "renderer_version": receipt["renderer_version"],
        }
    if command == "segment":
        # The resident inference path adds provenance without changing the
        # retained mask or any of the existing observation fields.
        provenance = {"input_rgb8_digest", "input_preprocessing_version", "request_digest"}
        return receipt | {
            "metadata": {key: value for key, value in receipt["metadata"].items()
                         if key not in provenance},
        }
    return receipt


def configuration(work, mode, diagnostics):
    env = {key: value for key, value in os.environ.items() if not key.startswith("QUANTA_")}
    for key, name in (("HOME", "home"), ("XDG_CACHE_HOME", "xdg-cache"),
                      ("XDG_CONFIG_HOME", "xdg-config"), ("XDG_DATA_HOME", "xdg-data"),
                      ("TMPDIR", "tmp")):
        directory = work / name
        directory.mkdir()
        env[key] = str(directory)
    checkpoint = work / "fake-checkpoint"
    checkpoint.write_bytes(b"Quanta conformance test worker")
    env.update({
        "QUANTA_CACHE_DIR": str(work / "action-cache"),
        "QUANTA_MEMORY_CACHE_BYTES": str(MEMORY_CACHE_BYTES),
        "QUANTA_DISK_CACHE_BYTES": str(DISK_CACHE_BYTES),
        "QUANTA_WORKING_MEMORY_BYTES": str(WORKING_MEMORY_BYTES),
        "QUANTA_SAM31_WORKER": str(workloads.FIXTURES / "sam31/fake_worker.py"),
        "QUANTA_SAM31_CHECKPOINT": str(checkpoint),
        "QUANTA_SAM31_WEIGHTS_SHA256": workloads.digest(checkpoint),
        "QUANTA_SAM31_PYTHON": sys.executable,
        "QUANTA_SAM31_TEST_CALLS": str(work / "segmentation-invocations"),
    })
    if mode:
        env["QUANTA_CACHE_MODE"] = mode
    if diagnostics:
        env["QUANTA_TRACE"] = "1"
    return env


def kilobytes(pid, name):
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith(f"{name}:"):
            return int(line.split()[1])
    raise RuntimeError(f"Linux process lacks {name}")


class Cli:
    def __init__(self, binary, env, logs):
        self.binary, self.env, self.logs = binary, env, logs
        self.initialization_ns = 0

    def call(self, command, request):
        with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stdin:
            stdin.write(canonical(request).encode())
            stdin.seek(0)
            begin = time.monotonic_ns()
            child = subprocess.Popen([self.binary, command, "--json", "-"],
                                     stdin=stdin, stdout=stdout, stderr=self.logs, env=self.env)
            while True:
                pid, status, usage = os.wait4(child.pid, os.WNOHANG)
                if pid:
                    break
                if time.monotonic_ns() - begin > TIMEOUT_SECONDS * 10**9:
                    child.kill()
                    child.wait()
                    raise TimeoutError(f"CLI {command} exceeded {TIMEOUT_SECONDS}s")
                time.sleep(0.001)
            duration = time.monotonic_ns() - begin
            child.returncode = os.waitstatus_to_exitcode(status)
            stdout.seek(0)
            response = json.load(stdout)
            return response, child.returncode != 0, duration, usage.ru_maxrss

    def close(self):
        pass


class Mcp:
    def __init__(self, binary, env, logs):
        begin = time.monotonic_ns()
        self.child = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=logs, env=env, bufsize=0)
        self.buffer = bytearray()
        self.next_id = 1
        try:
            request = self.send("initialize", {
                "protocolVersion": "2024-11-05", "capabilities": {},
                "clientInfo": {"name": "quanta-architecture-benchmark", "version": "1"},
            })
            self.read({request})
            self.send("notifications/initialized", None)
        except BaseException:
            self.close()
            raise
        self.initialization_ns = time.monotonic_ns() - begin

    def send(self, method, arguments):
        body = {"jsonrpc": "2.0", "method": method}
        if arguments is not None:
            body.update(id=self.next_id, params=arguments)
            self.next_id += 1
        self.child.stdin.write((canonical(body) + "\n").encode())
        return body.get("id")

    def read(self, pending):
        deadline = time.monotonic() + TIMEOUT_SECONDS
        while True:
            boundary = self.buffer.find(b"\n")
            if boundary != -1:
                body = json.loads(self.buffer[:boundary])
                del self.buffer[:boundary + 1]
                if "id" not in body:
                    continue
                if body["id"] not in pending or "error" in body:
                    raise RuntimeError(body)
                return body["id"], body["result"]
            if not select.select([self.child.stdout], [], [], max(0, deadline - time.monotonic()))[0]:
                raise TimeoutError(f"MCP requests {pending} exceeded {TIMEOUT_SECONDS}s")
            chunk = os.read(self.child.stdout.fileno(), 64 * 1024)
            if not chunk:
                raise RuntimeError(f"MCP closed before returning requests {pending}")
            self.buffer.extend(chunk)

    def tool(self, command, arguments):
        return self.send("tools/call", {"name": f"quanta_{command}", "arguments": arguments})

    def call(self, command, request):
        begin = time.monotonic_ns()
        _, response = self.read({self.tool(command, request)})
        duration = time.monotonic_ns() - begin
        return (response["structuredContent"], response.get("isError", False), duration,
                kilobytes(self.child.pid, "VmHWM"))

    def batch(self, requests):
        begin = time.monotonic_ns()
        order = [self.tool(command, arguments) for command, arguments in requests]
        pending, responses = set(order), {}
        while pending:
            request, response = self.read(pending)
            pending.remove(request)
            responses[request] = response
        duration = time.monotonic_ns() - begin
        return ([responses[request]["structuredContent"] for request in order],
                any(response.get("isError", False) for response in responses.values()),
                duration, kilobytes(self.child.pid, "VmHWM"))

    def close(self):
        self.child.stdin.close()
        try:
            status = self.child.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
            raise
        finally:
            self.child.stdout.close()
        if status != 0:
            raise RuntimeError(f"MCP exited with status {status}")


def apparent_bytes(directory):
    return sum(path.stat().st_size for path in directory.rglob("*") if path.is_file())


def artifact_data(response, previous, verified):
    records = []
    artifacts = [response.get(field) for field in ("pixels", "preview")]
    if response.get("pixels") and response["pixels"]["digest"] != response["pixel_digest"]:
        raise ValueError("packed artifact digest differs from the pixel receipt")
    if "aligned_previews" in response:
        artifacts.extend(response["aligned_previews"].values())
    if response.get("destination") and response.get("digest"):
        artifacts.append({"path": response["destination"], "digest": response["digest"]})
    for artifact in filter(None, artifacts):
        path = Path(artifact["path"])
        stat = path.stat()
        signature = stat.st_ino, stat.st_mtime_ns, stat.st_size
        key = path, signature
        if key not in verified:
            verified[key] = workloads.digest(path)
        actual = verified[key]
        if actual != artifact["digest"]:
            raise ValueError(f"artifact digest differs from receipt for {path.name}")
        records.append({
            "bytes": stat.st_size,
            "sha256": actual,
            "same_artifact_rewritten": path in previous and previous[path] != signature,
        })
        previous[path] = signature
    return records


def run_trace(args, source, trial, name, scenario):
    cls = Cli if args.transport == "cli" else Mcp
    with tempfile.TemporaryDirectory(prefix="quanta-architecture-", dir=args.temp_dir) as temporary:
        work = Path(temporary)
        env = configuration(work, args.cache_mode, args.diagnostics)
        paths = {source: "$SOURCE", work: "$WORK", workloads.ROOT: "$REPO"}
        events, previous, verified = [], {}, {}
        logs = work / "stderr"
        with logs.open("wb") as stderr, logs.open("r") as diagnostics:
            transport = cls(args.binary, env, stderr)
            begin = time.monotonic_ns()

            def request_paths(command, request):
                if command == "export":
                    request["destination"] = str(work / request["destination"])
                request["document"] = str(work / "document.quanta")
                return request

            def call(label, command, **request):
                if command == "mcp_batch":
                    requests = [(step, request_paths(step, fields)) for step, fields in request["requests"]]
                    body, failed, elapsed, rss = transport.batch(requests)
                    request["requests"] = [list(item) for item in requests]
                else:
                    body, failed, elapsed, rss = transport.call(command, request_paths(command, request))
                if failed:
                    raise ValueError(f"{name}/{label}: {normalize(body, paths)}")
                responses = body if isinstance(body, list) else [body]
                artifacts = [artifact for response in responses
                             for artifact in artifact_data(response, previous, verified)]
                receipt = normalize(body, paths)
                entries = []
                for line in diagnostics.readlines():
                    try:
                        entries.append(json.loads(line))
                    except json.JSONDecodeError:
                        continue
                evidence = {}
                if command == "segment":
                    evidence["segmentation"] = {
                        key: receipt["metadata"][key]
                        for key in ("input_pixel_digest", "input_rgb8_digest", "raster_digest")
                        if key in receipt["metadata"]
                    } | {"mask_ids": receipt["mask_ids"]}
                events.append({
                    "step": label, "command": command, "request": normalize(request, paths),
                    "receipt_sha256": receipt_digest(receipt),
                    "comparable_receipt_sha256": receipt_digest(comparable_receipt(command, receipt)),
                    "work_ns": elapsed, "process_peak_rss_kib": rss, "artifacts": artifacts,
                    "diagnostics": normalize(entries, paths),
                } | evidence | {key: receipt[key] for key in ("frame", "pixel_digest", "settings")
                                if key in receipt})
                return body

            try:
                request = {"source": str(source)}
                if name == "oriented-warp-roi":
                    request["interpretation"] = "srgb-v1"
                opened = call("open", "open", **request)
                scenario(call, opened["head"])
            finally:
                transport.close()
            total = time.monotonic_ns() - begin
        invocation_log = work / "segmentation-invocations"
        invocations = len(invocation_log.read_text().splitlines()) if invocation_log.exists() else 0
        segment_requests = sum(event["command"] == "segment" for event in events)
        if invocations != segment_requests:
            raise ValueError(f"{name}: {invocations} worker calls for {segment_requests} fresh keys")
        return {
            "scenario": name, "trial": trial, "source_sha256": opened["source"]["identity"]["digest"],
            "source_interpretation": opened["source"]["identity"]["interpretation"],
            "initialization_ns": transport.initialization_ns,
            "trace_wall_ns": total, "commands_ns": sum(event["work_ns"] for event in events),
            "process_peak_rss_kib": max(event["process_peak_rss_kib"] for event in events),
            "retained_document_bytes": apparent_bytes(work / "document.quanta"),
            "retained_action_cache_bytes": apparent_bytes(work / "action-cache"),
            "retained_xdg_cache_bytes": apparent_bytes(work / "xdg-cache"),
            "segmentation_worker_invocations": invocations,
            "events": events,
        }


def verify_reuse(args, trial):
    name = trial["scenario"]
    events = trial["events"]
    command_traces = [trace for event in events for trace in event["diagnostics"]
                      if isinstance(trace, dict) and trace.get("result") == "ok"]
    high_water = max((record.get("working_high_water_bytes", 0) for record in command_traces),
                     default=0)
    largest_request = max((record.get("working_reserved_bytes", 0) for record in command_traces),
                          default=0)
    if high_water > max(WORKING_MEMORY_BYTES, largest_request):
        raise ValueError(f"{name}: concurrent working reservations exceeded the configured budget")
    if name == "mcp-fanout":
        renders = sum(record["renders"] for record in command_traces)
        joins = sum(record["inflight_joins"] for record in command_traces)
        if renders != 1 or joins < 1:
            raise ValueError(f"{name}: expected one render and at least one in-flight join")
    if name not in {f"repeat-{i:02d}" for i in range(1, 6)}:
        return
    if len(command_traces) != len(events):
        raise ValueError(f"{name}: expected one diagnostic record per successful request")
    counts = {key: sum(record[key] for record in command_traces)
              for key in ("decodes", "renders", "encodes")}
    decode_limit = 1 if args.transport == "mcp" else 2
    if not (1 <= counts["decodes"] <= decode_limit and counts["renders"] == counts["encodes"] == 1):
        raise ValueError(f"{name}: unexpected work counters {counts}")
    if any(artifact["same_artifact_rewritten"]
           for event in events for artifact in event["artifacts"]):
        raise ValueError(f"{name}: rewritten artifact on an exact repeat")


def statistics_ns(samples):
    ordered = sorted(samples)
    return {"median_ns": statistics.median(ordered),
            "p95_ns": ordered[math.ceil(0.95 * len(ordered)) - 1], "samples": len(ordered)}


def summarize(trials):
    scenarios = defaultdict(list)
    steps = defaultdict(lambda: defaultdict(list))
    warm = defaultdict(list)
    for result in trials:
        name = result["scenario"]
        scenarios[name].append(result["commands_ns"])
        for event in result["events"]:
            steps[name][event["step"]].append(event["work_ns"])
            if name.startswith("repeat-") and event["step"].startswith("render-") and event["step"] != "render-00":
                warm[name].append(event["work_ns"])
    return {
        name: {"total": statistics_ns(samples),
               "steps": {step: statistics_ns(times) for step, times in steps[name].items()}}
        | ({"subsequent_renders": statistics_ns(warm[name])} if name in warm else {})
        for name, samples in scenarios.items()
    }


def fingerprints(trials, field):
    receipts = {}
    for result in trials:
        name = result["scenario"]
        outcome = {event["step"]: event[field] for event in result["events"]}
        if name in receipts and receipts[name] != outcome:
            raise ValueError(f"{name}: receipts differ between trials")
        receipts[name] = outcome
    return receipts


def verify_oracle(trials, oracle_paths):
    fingerprints(trials, "receipt_sha256")
    if not oracle_paths:
        return
    field = "comparable_receipt_sha256"
    actual = fingerprints(trials, field)
    oracle = {}
    for path in oracle_paths:
        source = path.read_bytes()
        if path.suffix == ".gz":
            source = gzip.decompress(source)
        for name, receipts in fingerprints(json.loads(source)["trials"], field).items():
            if name in oracle and receipts != oracle[name]:
                raise ValueError(f"{name}: provided oracles disagree")
            oracle[name] = receipts
    for name, receipts in actual.items():
        if name not in oracle:
            raise ValueError(f"{name}: oracle has no matching trace")
        if receipts.keys() != oracle[name].keys():
            raise ValueError(f"{name}: oracle has a different step sequence")
        for step, value in receipts.items():
            if value != oracle[name][step]:
                raise ValueError(f"{name}/{step}: result differs from oracle")


def machine(path):
    hardware = {}
    for row in Path("/proc/cpuinfo").read_text().split("\n\n")[0].splitlines():
        key, value = row.split(":", 1)
        if key.strip() in {"model name", "flags", "Features"}:
            hardware[key.strip()] = value.strip()
    hardware["affinity"] = sorted(os.sched_getaffinity(0))
    hardware["platform"] = platform.platform()
    hardware["os"] = platform.freedesktop_os_release().get("PRETTY_NAME")
    hardware["python"] = platform.python_version()
    hardware["scratch_capacity_bytes"] = shutil.disk_usage(path).total
    for name in ("memory.max", "cpu.max"):
        source = Path("/sys/fs/cgroup") / name
        if source.exists():
            hardware[name] = source.read_text().strip()
    return hardware


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--toolchain", required=True)
    parser.add_argument("--build", default="cargo build --locked --release -p quanta-cli -p quanta-mcp")
    parser.add_argument("--transport", choices=("cli", "mcp"), required=True)
    parser.add_argument("--cache-mode", choices=("off", "memory", "enabled", "reference"))
    parser.add_argument("--diagnostics", action="store_true")
    parser.add_argument("--assert-reuse", action="store_true",
                        help="assert decode, render, encode and artifact reuse on benchmark photos")
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--scenario", action="append")
    parser.add_argument("--raw-cache", type=Path)
    parser.add_argument("--dataset", type=Path, help="sha256sum-style manifest for optional JPEGs")
    parser.add_argument("--oracle", type=Path, action="append", default=[])
    parser.add_argument("--temp-dir", type=Path, default=Path(tempfile.gettempdir()))
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.repetitions < 1:
        parser.error("repetitions must be positive")
    if args.assert_reuse and not (args.diagnostics and (
            args.cache_mode == "enabled" or args.transport == "mcp" and args.cache_mode == "memory")):
        parser.error("reuse assertions require diagnostics and a persistent or MCP memory cache")
    args.binary = args.binary.resolve(strict=True)
    inputs = workloads.verify_sources(args.raw_cache, args.dataset)
    scenarios = workloads.scenarios(inputs)
    if args.transport != "mcp":
        scenarios.pop("mcp-fanout")
    names = ([name for name in scenarios if name != "retained-history"]
             if args.scenario is None else args.scenario)
    if set(names) - scenarios.keys() or len(names) != len(set(names)):
        parser.error(f"choose distinct scenarios from {', '.join(scenarios)}")
    sources = {}
    for name in names:
        source, expected = inputs[scenarios[name][0]]
        source = source.resolve(strict=True)
        if workloads.digest(source) != expected:
            raise ValueError(f"{source.name} does not match its corpus checksum")
        sources[name] = (source, expected)
    runner_digest = workloads.digest(Path(__file__))
    workloads_digest = workloads.digest(Path(workloads.__file__))
    trials = []
    for trial in range(args.repetitions):
        for name in names:
            source, expected = sources[name]
            print(f"{args.transport} {args.cache_mode or 'released'} {trial + 1}/{args.repetitions} {name}",
                  file=sys.stderr, flush=True)
            row = run_trace(args, source, trial, name, scenarios[name][1])
            if row["source_sha256"] != expected:
                raise ValueError(f"{name}: open receipt does not match its corpus checksum")
            if args.assert_reuse:
                verify_reuse(args, row)
            trials.append(row)
    verify_oracle(trials, args.oracle)
    report = {
        "schema": 1, "binary_sha256": workloads.digest(args.binary), "commit": args.commit,
        "toolchain": args.toolchain, "build": args.build, "transport": args.transport,
        "dataset_manifest_sha256": workloads.digest(args.dataset) if args.dataset else None,
        "cache_mode": args.cache_mode, "diagnostics": args.diagnostics,
        "memory_cache_budget_bytes": MEMORY_CACHE_BYTES, "disk_cache_budget_bytes": DISK_CACHE_BYTES,
        "working_memory_budget_bytes": WORKING_MEMORY_BYTES,
        "runner_sha256": runner_digest, "workloads_sha256": workloads_digest,
        "assert_reuse": args.assert_reuse,
        "fake_worker_sha256": workloads.digest(workloads.FIXTURES / "sam31/fake_worker.py"),
        "machine": machine(args.temp_dir), "trials": trials, "summary": summarize(trials),
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    report_bytes = (canonical(report) + "\n").encode()
    if args.output.suffix == ".gz":
        report_bytes = gzip.compress(report_bytes, mtime=0)
    args.output.write_bytes(report_bytes)


if __name__ == "__main__":
    main()
