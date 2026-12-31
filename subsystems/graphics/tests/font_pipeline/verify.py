#!/usr/bin/env python3
"""Real converter/Cargo/linker regression. Requires native binutils and npm ci.

All build products stay in Cargo target/OUT_DIR; evidence goes in --report.
Run from the repository root. Never cleans or removes a target directory.
"""

from contextlib import contextmanager
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import time


def content(path):
    # The converter writes its command line, with the output path, in a comment.
    # The build cache can restore a file that another target directory made.
    data = path.read_bytes()
    return re.sub(rb"(?m)^ \* Opts: .*$", b"", data) if path.suffix == ".c" else data


def snapshot(paths):
    return {
        str(path): {"sha256": hashlib.sha256(content(path)).hexdigest(),
                    "mtime_ns": path.stat().st_mtime_ns}
        for path in sorted(paths)
    }


def lvgl_outputs(messages):
    outputs = [Path(message["out_dir"]) for message in messages
               if message.get("reason") == "build-script-executed"
               and "#lvgl-rust-sys@" in message.get("package_id", "")]
    assert len(outputs) == 1, f"Expected one current LVGL build, got {outputs}"
    return [outputs[0] / "liblvgl.a", outputs[0] / "bindings.rs"]


def graphics_output(messages):
    # Match the package name, not the whole identifier: a path dependency's
    # identifier also contains its checkout path, which may contain "graphics".
    outputs = [Path(message["out_dir"]) for message in messages
               if message.get("reason") == "build-script-executed"
               and "#xila-graphics@" in message.get("package_id", "")]
    assert len(outputs) == 1, f"Expected one current Graphics build, got {outputs}"
    return outputs[0]


def build_script_stdout(out_dir):
    # Cargo 1.100+ stores build script stdout at <unit>/run/stdout instead of <unit>/output.
    for candidate in (out_dir.parent / "run/stdout", out_dir.parent / "output"):
        if candidate.is_file():
            return candidate.read_text()
    raise FileNotFoundError(f"Missing Cargo build script output under {out_dir.parent}")


@contextmanager
def restore_manifest(manifest):
    original = manifest.read_bytes()
    try:
        yield
    finally:
        if manifest.read_bytes() != original:
            manifest.write_bytes(original)


def set_fallback(manifest, locale):
    # 0.2 moves fallback configuration from the environment into crate metadata.
    source = manifest.read_text()
    prefix, section, metadata = source.partition("[package.metadata.i18n]")
    updated, count = re.subn(r"(?m)^fallback\s*=.*$", "fallback = " + json.dumps([locale]), metadata, count=1)
    if not section or count != 1:
        raise ValueError("missing i18n fallback metadata")
    result = prefix + section + updated
    if source != result:
        manifest.write_text(result)


def verify():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", type=Path, default=Path("target/font-pipeline"))
    parser.add_argument("--report", type=Path, default=Path("target/font-pipeline-evidence"))
    args = parser.parse_args()
    target, report = args.target.resolve(), args.report.resolve()
    report.mkdir(parents=True, exist_ok=True)
    records = []

    def command(cmd, name, env=None):
        start = time.monotonic()
        result = subprocess.run(cmd, env=env, text=True, capture_output=True)
        (report / f"{name}.stdout").write_text(result.stdout)
        (report / f"{name}.stderr").write_text(result.stderr)
        records.append({"command": cmd, "status": result.returncode,
                        "seconds": time.monotonic() - start})
        (report / "commands.json").write_text(json.dumps(records, indent=2))
        if result.returncode:
            raise RuntimeError(f"{name} failed; see {report / (name + '.stderr')}")
        return result.stdout

    results = []
    phases = [("en", "en"), ("fr", "en"), ("en", "en"), ("en", "fr")]
    # Additional unchanged-configuration invocations test Cargo's own freshness
    # tracking, not just the helper's direct cache validation.
    phases += [("en", "fr")] * 3 + [("en", "en")]
    for index, (locale, fallback) in enumerate(phases):
        name = f"{index}-{locale}-{fallback}"
        set_fallback(Path("subsystems/graphics/Cargo.toml"), fallback)
        env = dict(os.environ, CARGO_TARGET_DIR=str(target),
                   EMBEDDED_I18N_LOCALE=locale)
        # The checks expect the default sizes.
        env.pop("XILA_FONT_SIZES", None)
        output = command([
            "cargo", "rustc", "--manifest-path", "subsystems/graphics/tests/font_link/Cargo.toml",
            "--tests", "--message-format=json", "-vv", "--", "-C",
            f"link-arg=-Wl,-Map={report / 'link.map'}",
        ], name, env)
        messages = [json.loads(line) for line in output.splitlines() if line.startswith('{')]
        executables = [m["executable"] for m in messages if m.get("executable")]
        assert len(executables) == 1, executables
        executable = executables[0]
        command([executable, "--nocapture"], f"{name}-tests", env)
        out = graphics_output(messages)
        build_output = build_script_stdout(out)
        current_sources = [Path(line.removeprefix("cargo:rerun-if-changed="))
                           for line in build_output.splitlines()
                           if line.startswith("cargo:rerun-if-changed=") and line.endswith(".generated.c")]
        generated = snapshot(current_sources)
        # One glyph set for each build: six fonts with fixed symbol names.
        assert len(generated) == 6, f"Expected the six fonts of one glyph set, got {len(generated)}"
        archive = out / "libfont_assets.a"
        members = command(["ar", "t", str(archive)], f"{name}-archive").splitlines()
        assert len(members) == 6 and all("-xila_font_" in member for member in members), members
        assert re.search(r"^Font sizes \[10, 14, 18, 28\], glyph set r[0-9a-f]{16}: ", build_output, re.M), "Missing glyph set"
        selected = members
        native = snapshot(lvgl_outputs(messages))
        nm = command(["nm", "-S", "--size-sort", executable], f"{name}-symbols")
        archive_nm = command(["nm", "-S", "--size-sort", str(archive)], f"{name}-archive-symbols")

        def bitmap_sizes(text):
            return sorted(int(match, 16) for match in re.findall(
                r"^[0-9a-f]+\s+([0-9a-f]+)\s+\w\s+glyph_bitmap$", text, re.M))

        selected_symbols = []
        member = None
        for line in archive_nm.splitlines():
            if line.endswith(".o:"):
                member = line[:-1]
            elif member in selected:
                selected_symbols.append(line)
        sizes = bitmap_sizes(nm)
        assert len(bitmap_sizes(archive_nm)) == 6
        assert len(sizes) == 6 and sizes == bitmap_sizes("\n".join(selected_symbols)), sizes
        command(["size", "-A", executable], f"{name}-size")
        link_map = (report / "link.map").read_text()
        (report / f"{name}.map").write_text(link_map)
        for member in selected:
            assert member in link_map, f"Missing selected object {member} from linker map"
        linked_fonts = set(re.findall(r"[\w-]+-xila_font_\w+\.generated\.o", link_map))
        assert linked_fonts == set(selected), (linked_fonts, selected)
        # Prove that the archive holds only the selected fonts, independently
        # of section GC. Disabling
        # GC on the entire OS pulls unrelated unimplemented OS stubs into this
        # small Rust fixture; this address-only C probe uses the real font
        # objects/headers, with typed callback stubs that are never called.
        if index < 4:
            lvgl_output = next(iter(native))
            metadata = build_script_stdout(Path(lvgl_output).parent)
            includes = re.search(r"cargo:INCLUDE_PATHS=(.*)", metadata).group(1).split(';')
            defines = re.search(r"cargo:DEFINES=(.*)", metadata).group(1)
            cflags = re.search(r"cargo:CFLAGS=(.*)", metadata).group(1)
            names = [re.search(r"(xila_font_\w+)\.generated\.o$", member).group(1) for member in selected]
            probe = report / f"{name}-archive-probe.c"
            probe.write_text('#include "lvgl.h"\n'
                + '\n'.join(f'extern const lv_font_t {symbol};' for symbol in names)
                + '\nstatic const lv_font_t *volatile selected[] = {' + ','.join('&' + symbol for symbol in names) + '};\n'
                + 'bool lv_font_get_glyph_dsc_fmt_txt(const lv_font_t *f, lv_font_glyph_dsc_t *d, uint32_t c, uint32_t n) { return false; }\n'
                + 'const void *lv_font_get_bitmap_fmt_txt(lv_font_glyph_dsc_t *d, lv_draw_buf_t *b) { return NULL; }\n'
                + 'int main(void) { for (unsigned i = 0; i < 6; ++i) if (!selected[i]) return 1; return 0; }\n')
            probe_exe = report / f"{name}-archive-probe"
            probe_map = report / f"{name}-archive-probe.map"
            flags = [f"-I{path}" for path in includes if path]
            flags += [f"-D{entry}" for entry in re.split('[;,]', defines + ';' + cflags) if entry]
            command(["cc", str(probe), str(archive), *flags, "-Wl,--no-gc-sections",
                     f"-Wl,-Map={probe_map}", "-o", str(probe_exe)], f"{name}-probe-link")
            command([str(probe_exe)], f"{name}-probe-run")
            probe_nm = command(["nm", "-S", "--size-sort", str(probe_exe)], f"{name}-probe-symbols")
            assert bitmap_sizes(probe_nm) == sizes, "Archive font data differs from the linked fonts"
        stats = re.search(r"Font sources: generated (\d+), reused (\d+)", build_output)
        assert stats, "Missing converter reuse evidence"
        if index:
            assert native == results[0]["lvgl"], "Locale switch rebuilt LVGL or bindings"
        # English with a French fallback has the same glyph set as French
        # with an English fallback, so phases 1 and 3 to 6 share the sources.
        same_set = {2: 0, 3: 1, 4: 1, 5: 1, 6: 1, 7: 0}.get(index)
        if index in (2, 3, 7):
            if index < 4:
                assert generated == results[same_set]["generated"], "Locale switch regenerated cached C sources"
            assert stats.groups() == ("0", "6"), stats.groups()
        elif 4 <= index <= 6:
            assert stats.groups() == ("1", "5"), stats.groups()
            assert {p: v["sha256"] for p, v in generated.items()} == {
                p: v["sha256"] for p, v in results[same_set]["generated"].items()}
        results.append({"locale": locale, "fallback": fallback, "generated": generated,
                        "lvgl": native, "bitmap_sizes": sizes, "members": members, "selected": selected,
                        "generation": stats.groups(), "out_dir": str(out)})
        (report / "results.json").write_text(json.dumps(results, indent=2))
        damaged = Path(next(iter(generated)))
        if index == 3:
            damaged.unlink()
        elif index == 4:
            Path(f"{damaged}.json").unlink()
            Path(f"{damaged}.partial").write_text("interrupted converter output")
        elif index == 5:
            damaged.write_text("corrupt cached output")
        elif index == 6:
            # A deliberately planted archive member must not survive rebuilding.
            stale = report / "stale-font.o"
            stale.write_bytes(subprocess.check_output(["ar", "p", str(archive), members[0]]))
            command(["ar", "r", str(archive), str(stale)], f"{name}-plant-stale")
            planted = command(["ar", "t", str(archive)], f"{name}-planted-members")
            assert "stale-font.o" in planted
    assert results[0]["bitmap_sizes"] == results[2]["bitmap_sizes"]
    assert results[1]["bitmap_sizes"] == results[3]["bitmap_sizes"]
    assert sum(results[0]["bitmap_sizes"]) < sum(results[1]["bitmap_sizes"])
    print(f"Verified the glyph set archive without section GC and cached generation: {report}")


if __name__ == "__main__":
    # Restore the checked-in defaults even if a Cargo/linker probe fails.
    with restore_manifest(Path("subsystems/graphics/Cargo.toml")):
        verify()
