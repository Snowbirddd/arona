"""One-command proof for DELUSIONAL_ROADMAP.md: python scripts/proof.py [--measure]"""
import pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
BASE_LOC = 45550  # non-test, non-blank Rust LOC of arona_ui + arona_core (updated after appearance Phases 1-7)


def non_test_lines(text):
    """Non-blank lines outside `#[cfg(test)] mod x { .. }` blocks (relies on rustfmt)."""
    out, skip, pending = [], None, False
    for line in text.splitlines():
        if skip is not None:
            if line.rstrip() == skip + "}":
                skip = None
            continue
        s = line.strip()
        if s == "#[cfg(test)]":
            pending = True
            continue
        m = re.match(r"(\s*)(pub(\(crate\))? )?mod \w+ \{$", line)
        if pending and m:
            skip, pending = m.group(1), False
            continue
        pending = False
        if s:
            out.append(line)
    return out


def sources(crate):
    return sorted((ROOT / "crates" / crate / "src").rglob("*.rs"))


def measure():
    loc = sum(len(non_test_lines(p.read_text("utf-8"))) for c in ("arona_ui", "arona_core") for p in sources(c))
    ui = ROOT / "crates/arona_ui/src"
    side = [ui / "sidebar.rs"] if (ui / "sidebar.rs").exists() else sorted((ui / "sidebar").rglob("*.rs"))
    sidebar = sum(1 for p in side for l in p.read_text("utf-8").splitlines() if l.strip())
    return loc, sidebar


def main():
    loc, sidebar = measure()
    print(f"non-test LOC {loc} (baseline {BASE_LOC})  sidebar {sidebar}")
    if "--measure" in sys.argv:
        return
    failed = []
    if loc > BASE_LOC:
        failed.append("LOC budget")
    if sidebar > 1550:
        failed.append("sidebar <= 1550")
    if subprocess.run(["cargo", "test", "--workspace", "--quiet"], cwd=ROOT).returncode:
        failed.append("cargo test")
    bench = ["cargo", "run", "--quiet", "--release", "-p", "arona_core", "--example", "palette_bench"]
    if subprocess.run(bench, cwd=ROOT).returncode:
        failed.append("palette p99 < 2ms")
    print("FAILED: " + ", ".join(failed) if failed else "ALL CHECKS PASSED")
    sys.exit(bool(failed))


main()
