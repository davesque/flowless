"""
Run the Rust tests with LLVM instrumentation and report executable source lines.
"""

import html
import json
import logging
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
REPORT = ROOT / "target" / "coverage"


def llvm_tool(name):
    """
    Prefer the Rust toolchain's LLVM tools, then use the system installation.
    """
    override = os.getenv(name.upper().replace("-", "_"))
    if override:
        return override
    lib = subprocess.check_output(["rustc", "--print", "target-libdir"], text=True)
    bundled = Path(lib.strip()).parent / "bin" / name
    if bundled.exists():
        return str(bundled)
    path = shutil.which(name)
    if not path:
        raise SystemExit(
            f"Missing {name}. Install llvm-tools-preview via rustup or put matching LLVM tools on PATH."
        )
    return path


def measure(directory):
    """
    Collect profiles in a fresh directory, reusing the instrumented build.
    """
    cov = llvm_tool("llvm-cov")
    profdata = llvm_tool("llvm-profdata")
    env = dict(
        os.environ,
        CARGO_TARGET_DIR=str(REPORT / "build"),
        LLVM_PROFILE_FILE=str(directory / "%m-%p.profraw"),
    )
    env["RUSTFLAGS"] = env.get("RUSTFLAGS", "") + " -C instrument-coverage"
    cargo = ["cargo", "test", "--locked", "--tests"]
    logging.info("Building instrumented tests...")
    messages = subprocess.check_output(
        [*cargo, "--no-run", "--message-format=json-render-diagnostics"],
        env=env,
        text=True,
    )
    objects = []
    for line in messages.splitlines():
        artifact = json.loads(line)
        if artifact.get("executable") and artifact["target"]["name"] == "flowless":
            if objects:
                objects.append("-object")
            objects.append(artifact["executable"])

    if shutil.which("delta"):
        cargo.extend(["--", "--include-ignored", "--skip", "benchmark_stream"])
    else:
        logging.warning(
            "Delta is unavailable. Its optional integration tests will be skipped."
        )
    subprocess.run(cargo, env=env, check=True)

    logging.info("Merging test profiles...")
    profile = directory / "merged.profdata"
    subprocess.run([profdata, "merge", "-sparse", directory, "-o", profile], check=True)
    return subprocess.check_output(
        [
            cov,
            "export",
            "-format=lcov",
            *objects,
            f"-instr-profile={profile}",
            str(ROOT / "src"),
        ],
        text=True,
    )


def report(lcov):
    """
    Use the same line counts for the console and the expandable HTML report.
    """
    sections = []
    covered = total = 0
    for record in lcov.split("end_of_record"):
        lines = record.strip().splitlines()
        if not lines:
            continue
        path = Path(lines[0].removeprefix("SF:"))
        if path.name == "tests.rs":
            continue
        # Inline unit test modules are at the end of their respective files.
        source = path.read_text().split("#[cfg(test)]\nmod tests {")[0].splitlines()
        hits = {}
        for row in lines:
            if row.startswith("DA:"):
                number, count = map(int, row[3:].split(",")[:2])
                if number <= len(source):
                    hits[number] = count
        if not hits:
            continue
        passed = sum(count > 0 for count in hits.values())
        covered += passed
        total += len(hits)
        label = f"{path.relative_to(ROOT)}   {passed}/{len(hits)}   {passed / len(hits):.1%}"
        logging.info(label)
        sections.append(f"<details><summary>{html.escape(label)}</summary><pre>")
        for number, line in enumerate(source, 1):
            count = hits.get(number)
            kind = "skip" if count is None else "hit" if count else "miss"
            sections.append(
                f'<span class="{kind}">{number:4}  {hits.get(number, ""):>6}  {html.escape(line)}</span>\n'
            )
        sections.append("</pre></details>")
    if not total:
        raise SystemExit(
            "No executable source lines found. Check LLVM and rustc versions."
        )
    title = f"Flowless line coverage · {covered}/{total} · {covered / total:.1%}"
    output = REPORT / "index.html"
    output.write_text(f"""<!doctype html><meta charset="utf-8"><title>{title}</title>
<style>
body {{font: 16px system-ui; max-width: 68rem; margin: 3rem auto; padding: 0 1rem}}
summary {{cursor: pointer; padding: .7rem; background: #edf2f6; margin-top: .3rem; font-family: monospace; white-space: pre}}
pre {{overflow: auto; line-height: 1.5}} .hit {{background: #e4f7eb}} .miss {{background: #ffdad6}}
.skip {{color: #697382}}
</style><h1>{title}</h1>
<p>Open a file to see line numbers and execution counts. Green lines ran, red lines did not, and gray lines were unmeasured. Test code is excluded.</p>
{"".join(sections)}""")
    logging.info("%s\n%s", title, output)


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    REPORT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=REPORT) as tmp:
        report(measure(Path(tmp)))
