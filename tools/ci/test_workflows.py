"""Focused behavioral policy regressions for the current CI workflows."""

import os
import functools
import importlib.util
import itertools
import json
import pathlib
import re
import shutil
import subprocess
import tempfile
import textwrap
import tomllib
import unittest
from unittest import mock

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[2]
ACTIVE_WORKFLOWS = [
    path
    for path in (ROOT / ".github/workflows").glob("*.yml")
    if path.name != "cache-benchmark.yml"
]


# The required status checks of the branch rule "Protect main" of
# xila-project/core. A pull request runs the first list. The merge queue runs
# both lists.
PULL_REQUEST_CHECKS = [
    "Quality",
    "Host",
    "Bare metal",
]
QUEUE_CHECKS = [
    "Concurrency models",
    "Verification",
    "Xtensa",
    "WASM",
    "ABI (memory_32)",
    "ABI (memory_64)",
    "Localization",
    "SDK (aarch64-unknown-linux-gnu)",
    "SDK (riscv32imac-unknown-none-elf)",
    "SDK (riscv32imafc-unknown-none-elf)",
    "SDK (thumbv7em-none-eabihf)",
    "SDK (x86_64-unknown-linux-gnu)",
    "SDK (xtensa-esp32s3-elf)",
    "Build Core documentation",
]
# The only condition that a required job can have. GitHub counts a skipped job as
# passed. This condition is false only for a pull request, where the merge queue
# still has to run the job.
QUEUE_CONDITION = "github.event_name != 'pull_request'"
QUEUE_GATE = "Gate | The merge queue is active"


def check_names(key, body):
    """The names of the status checks that GitHub reports for one job."""
    name = body.get("name", key)
    matrix = body.get("strategy", {}).get("matrix")
    if matrix is None:
        return [name]
    axes = [axis for axis in matrix if axis != "include"]
    if axes and "include" in matrix or "exclude" in matrix:
        raise ValueError(f"job {key}: extend check_names for this matrix")
    values = [dict(zip(axes, row)) for row in itertools.product(*(matrix[axis] for axis in axes))]
    names = [
        re.sub(r"\$\{\{ matrix\.([\w-]+) \}\}", lambda match: str(row[match[1]]), name)
        for row in (matrix["include"] if not axes else values)
    ]
    if any("${{" in expanded for expanded in names) or len(set(names)) != len(names):
        raise ValueError(f"job {key}: the name must give each matrix job its own check")
    return names


def job(workflow, name):
    text = (ROOT / ".github/workflows" / workflow).read_text()
    return re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text, re.M | re.S)[1]


@functools.lru_cache
def configured_tasks(environment):
    """Resolve task inheritance and tools with Mise (scripts render at execution)."""
    result = subprocess.check_output(
        ["mise", "tasks", "ls", "--json"], cwd=ROOT, text=True,
        env=os.environ | {"MISE_ENV": environment},
    )
    tasks = {}
    for task in json.loads(result):
        task["run"] = "\n".join(task["run"])
        if not task.get("depends"):
            task.pop("depends", None)
        tasks[task["name"]] = task
    return tasks


@functools.lru_cache
def ci_config():
    config = tomllib.loads((ROOT / "mise.ci.toml").read_text())
    resolved = configured_tasks("ci")
    return config | {"tasks": {name: resolved[name] for name in config["tasks"]}}


class WorkflowPolicy(unittest.TestCase):
    def test_localization_checks_share_one_target_directory(self):
        script = ci_config()["tasks"]["ci:localization"]["run"]
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            command = (
                '#!/bin/sh\n'
                'printf "%s|%s|%s %s\\n" "$EMBEDDED_I18N_LOCALE" "$CARGO_TARGET_DIR" '
                '"${0##*/}" "$*" >> "$CALLS"\n'
            )
            for name in ("mise", "cargo"):
                executable = root / name
                executable.write_text(command)
                executable.chmod(0o755)
            calls = root / "calls"
            locales = ["en", "fr", "pl", "zh-CN"]
            target = str(root / "target/localization")
            env = os.environ | {
                "PATH": f"{directory}:{os.environ['PATH']}",
                "CALLS": str(calls), "CI_LOCALES": " ".join(locales),
                "CARGO_TARGET_ROOT": target,
            }
            subprocess.run(["bash", "-c", script], env=env, check=True, capture_output=True)
            manifest = "subsystems/graphics/tests/font_link/Cargo.toml"
            commands = [
                "mise run localization:check",
                f"cargo nextest run --manifest-path {manifest}",
                f"cargo test --manifest-path {manifest} --doc",
            ]
            self.assertEqual(
                calls.read_text().splitlines(),
                [f"{locale}|{target}|{command}" for locale in locales for command in commands],
            )

    def test_font_regressions_have_pinned_rust_and_node_tools(self):
        for environment in ["ci", "development"]:
            with self.subTest(environment=environment):
                task = configured_tasks(environment)["test:fonts"]
                self.assertIn("rustfmt", task["tools"]["rust"]["components"])
                self.assertEqual(task["tools"]["node"], "24.22.0")
        task = ci_config()["tasks"]["ci:host-font-tests"]
        self.assertIn("mise run test:fonts", task["run"])
        self.assertIn("cargo nextest run --manifest-path subsystems/graphics/tests/font_link/Cargo.toml", task["run"])
        self.assertIn("cargo test --manifest-path subsystems/graphics/tests/font_link/Cargo.toml --doc", task["run"])

    def test_regular_ci_uses_headless_audio_instead_of_native_audio_specific_checks(self):
        host = job("ci.yml", "host")
        tasks = ci_config()["tasks"]
        self.assertNotIn("ci:host-audio-clippy", tasks)
        self.assertNotIn("ci:host-audio-tests", tasks)
        self.assertNotIn("host-audio", host)
        lint = tomllib.loads((ROOT / "mise.toml").read_text())["tasks"]["clippy:host"]["run"]
        self.assertIn("--workspace", lint)
        self.assertNotIn("--package xila-drivers-headless", lint)
        self.assertNotIn("drivers_native/audio", lint)
        self.assertIn(
            "cargo nextest run --locked --workspace --features xila/graphics_rendering_xrgb8888,xila-graphics/headless_screen,xila-io-error/std",
            tasks["ci:host-tests"]["run"],
        )
        self.assertIn(
            "cargo test --locked --workspace --features xila/graphics_rendering_xrgb8888,xila-graphics/headless_screen,xila-io-error/std --doc",
            tasks["ci:host-tests"]["run"],
        )
        # Guards #711: environment crates must not link the C glue symbols twice.
        self.assertIn(
            "--features xila/graphics_rendering_xrgb8888,xila-testing/graphics --no-run",
            tasks["ci:host-tests"]["run"],
        )
        self.assertNotIn("apt:libasound2-dev", ci_config()["bootstrap"]["packages"])

    def test_native_abi_runs_without_network_and_checks_32_bit_layouts(self):
        tasks = ci_config()["tasks"]
        self.assertIn(
            "cargo nextest run --locked -p xila-abi-application --no-default-features",
            tasks["ci:host-tests"]["run"],
        )
        self.assertIn(
            "cargo test --locked -p xila-abi-application --no-default-features --doc",
            tasks["ci:host-tests"]["run"],
        )
        bare = tasks["ci:bare-metal"]
        self.assertIn("clippy", bare["tools"]["rust"]["components"])
        for target in ("thumbv7em-none-eabihf", "riscv32imac-unknown-none-elf", "riscv32imafc-unknown-none-elf"):
            self.assertIn(target, bare["tools"]["rust"]["targets"])
        for features in ("--no-default-features", "--features network"):
            self.assertIn(
                f'cargo clippy --locked -p xila-abi-application {features} --target "$target" -- -D warnings',
                bare["run"],
            )

    def test_native_loader_targets_cover_every_float_abi(self):
        task = ci_config()["tasks"]["ci:native-loader-targets"]
        # riscv32imafc is the only target whose hard-float ABI `rustc` hides from cfg.
        for target in ("thumbv7em-none-eabihf", "riscv32imac-unknown-none-elf", "riscv32imafc-unknown-none-elf"):
            self.assertIn(target, task["tools"]["rust"]["targets"])
            self.assertIn(target, task["run"])

    def test_ci_policy_uses_pinned_uv_dependencies(self):
        self.assertIn("mise run ci:policy-tests", job("ci.yml", "quality"))
        policy = ci_config()["tasks"]["ci:policy-tests"]
        self.assertIn("uv", policy["tools"])
        self.assertIn("uv run --no-project --with pyyaml==", policy["run"])

    def test_tool_versions_are_central_and_templates_do_not_install_tools_globally(self):
        shared = tomllib.loads((ROOT / "mise.toml").read_text())
        self.assertIn("rust_version", shared.get("vars", {}))
        self.assertIn("nightly_version", shared["vars"])
        ci = tomllib.loads((ROOT / "mise.ci.toml").read_text())
        self.assertIn("task_templates", ci)
        self.assertNotIn("tools", shared)
        self.assertNotIn("tools", ci)
        for filename in ["mise.ci.toml", "mise.development.toml"]:
            text = (ROOT / filename).read_text()
            for version in shared["vars"].values():
                self.assertNotIn(f'"{version}"', text, filename)
        self.assertNotIn("depends", ci["task_templates"]["ci:rust-format"])
        self.assertNotIn("depends", ci["task_templates"]["ci:node"])

    def test_formatting_resolves_only_its_own_tools_in_both_environments(self):
        for environment, cases in {
            "ci": {"ci:format-rust": {"rust"}, "ci:format-toml": {"taplo"}, "ci:quality-js": {"node"}},
            "development": {"format:rust": {"rust"}, "format:toml": {"taplo"}, "format:json": {"node"}},
        }.items():
            for name, expected_tools in cases.items():
                with self.subTest(environment=environment, task=name):
                    task = configured_tasks(environment)[name]
                    self.assertEqual(set(task["tools"]), expected_tools)
                    self.assertFalse(task.get("depends"))
                    if "rust" in expected_tools:
                        self.assertEqual(task["tools"]["rust"]["components"], ["rustfmt"])
                        self.assertFalse(task["tools"]["rust"].get("targets"))
        tasks = configured_tasks("ci")
        self.assertEqual(tasks["ci:abi"]["tools"]["rust"], {"version": "1.100.0", "profile": "minimal"})
        self.assertNotIn("tools", tomllib.loads((ROOT / "mise.development.toml").read_text()))

    def test_validation_jobs_call_the_same_ordered_leaf_tasks_as_local_wrappers(self):
        tasks = ci_config()["tasks"]
        groups = {
            ("ci.yml", "host"): ["ci:host-clippy", "ci:host-clippy-tls-recovery", "ci:host-wasm-clippy", "ci:host-tests", "ci:firmware", "ci:bare-metal", "ci:bare-metal-no-cas", "ci:native-loader-targets", "ci:stack-limit", "ci:profiling-task-tests", "ci:host-font-tests"],
            ("ci.yml", "wasm"): ["ci:wasm-clippy", "ci:wasm-audio-check", "ci:wasm-link-check", "ci:wasm-task-tests"],
            ("extended.yml", "abi-deep"): ["ci:abi-coverage", "ci:abi-miri", "ci:abi-miri-cross"],
        }
        for (workflow, group), leaves in groups.items():
            with self.subTest(group=group):
                wrapper = tasks[f"ci:{group}"]["run"]
                self.assertEqual(re.findall(r"^mise run ([\w:-]+)$", wrapper, re.M), leaves)
                self.assertNotIn("cargo ", wrapper)
                steps = re.findall(r"^      - name: .+\n        run: mise run (ci:[\w:-]+)$", job(workflow, group), re.M)
                if group == "host":
                    bare_metal_leaves = ["ci:bare-metal", "ci:bare-metal-no-cas", "ci:native-loader-targets", "ci:stack-limit"]
                    self.assertEqual(steps, [leaf for leaf in leaves if leaf not in bare_metal_leaves])
                    bare_metal = re.findall(r"^      - name: .+\n        run: mise run (ci:[\w:-]+)$",
                                            job(workflow, "bare-metal"), re.M)
                    self.assertEqual(bare_metal, bare_metal_leaves)
                else:
                    self.assertEqual(steps, leaves)
                for leaf in leaves:
                    task = tasks[leaf]
                    self.assertIn("run", task)
                    if leaf == "ci:wasm-browser-tests":
                        self.assertIn("node", task["tools"])
                        self.assertNotIn("depends", task)
                    else:
                        self.assertIn("rust", task["tools"])
                        self.assertIn("depends", task)

                # Exercise the wrapper shell without compiling or installing packages.
                # A failing leaf must prevent every subsequent leaf from running.
                with tempfile.TemporaryDirectory() as directory:
                    directory = pathlib.Path(directory)
                    mise = directory / "mise"
                    mise.write_text('#!/bin/sh\nprintf "%s\\n" "$2" >> "$CALLS"\n[ "$2" != "$FAIL_TASK" ]\n')
                    mise.chmod(0o755)
                    calls = directory / "calls"
                    env = os.environ | {"PATH": f"{directory}:{os.environ['PATH']}", "CALLS": str(calls)}
                    for failure in ["", leaves[1]]:
                        calls.write_text("")
                        result = subprocess.run(["bash", "-c", wrapper], env=env | {"FAIL_TASK": failure}, capture_output=True, text=True)
                        self.assertEqual(result.returncode, 1 if failure else 0, result.stderr)
                        self.assertEqual(calls.read_text().splitlines(), leaves[:2] if failure else leaves)

    def test_task_names_are_namespaced_and_developer_tasks_are_environment_scoped(self):
        shared = tomllib.loads((ROOT / "mise.toml").read_text())["tasks"]
        development = tomllib.loads((ROOT / "mise.development.toml").read_text()).get("tasks", {})
        ci = ci_config()["tasks"]
        for tasks in [shared, development, ci]:
            for name in tasks:
                self.assertRegex(name, r"^[a-z][a-z0-9-]*:[a-z][a-z0-9-]*$", name)
                self.assertNotIn("alias", tasks[name])
        for name in ["format:rust", "format:toml", "format:json", "format:all", "dev:before-commit"]:
            self.assertIn(name, development)
            self.assertNotIn(name, shared)
            self.assertNotIn(name, ci)
        for name in ["ci:format-rust", "ci:format-toml", "ci:quality-js", "ci:lint-workflows"]:
            self.assertIn("run", ci[name])
        for environment in [development, ci]:
            effective = shared | environment
            for name, task in effective.items():
                for dependency in task.get("depends", []):
                    self.assertIn(dependency, effective, (name, dependency))
                for callee in re.findall(r"mise run ([\w:-]+)", task.get("run", "")):
                    self.assertIn(callee, effective, (name, callee))
        for workflow in ACTIVE_WORKFLOWS:
            for callee in re.findall(r"mise run ([\w:-]+)", workflow.read_text()):
                self.assertIn(callee, shared | ci, (workflow.name, callee))

    def test_ci_cargo_wrapper_reuses_existing_mbx_only_when_enabled(self):
        ci = ci_config()
        self.assertIn("cargo", ci.get("wrappers", {}))
        wrapper = ci["wrappers"]["cargo"]
        self.assertEqual(wrapper["command"], "env")
        self.assertIn("XILA_MBX", wrapper["args"][0])
        self.assertIn("mbx", wrapper["args"][0])
        self.assertEqual(wrapper["env"]["MBX_CARGO_SHIM_MODE"], "1")
        for task in ci["tasks"].values():
            self.assertNotIn("mr-boxington", task.get("tools", {}))

    def test_build_cache_payloads_cover_all_cargo_target_layouts(self):
        builds = {
            "ci.yml": {"host": "target", "wasm": "target", "abi-memory-32": "target", "localization": "objects", "xtensa": "objects"},
            "extended.yml": {"coverage": "objects", "abi-deep": "objects"},
            "pages.yml": {"build": "objects"},
        }
        for workflow, names in builds.items():
            for name, mode in names.items():
                with self.subTest(workflow=workflow, job=name):
                    text = job(workflow, name)
                    self.assertEqual(text.count("xila-project/workspace/.github/actions/setup-rust@"), 1)
                    self.assertIn(f"cache-mode: {mode}", text)
                    self.assertIn('XILA_MBX: "1"', text)
                    self.assertIn("cache-generation: v1-", text)
                    self.assertNotIn("cache-key-suffix:", text)
                    self.assertNotIn("sccache", text.lower())
                    self.assertNotIn("Swatinem/rust-cache", text)
                    self.assertNotIn("RUSTC_WRAPPER:", text)
                    self.assertNotIn("RUSTC_WORKSPACE_WRAPPER:", text)

    def test_host_target_cache_includes_standalone_test_crates(self):
        self.assertIn("CARGO_TARGET_DIR: ${{ github.workspace }}/target", job("ci.yml", "host"))

    def test_abi_target_cache_uses_translation_workspace(self):
        self.assertIn("working-directory: .application-src/executables/wasm/tests/translation", job("ci.yml", "abi-memory-32"))

    def test_each_workflow_has_one_applications_revision(self):
        revisions = {}
        for workflow in ACTIVE_WORKFLOWS:
            text = workflow.read_text()
            content = yaml.safe_load(text)
            checkouts = [
                step["with"].get("ref")
                for body in content["jobs"].values()
                for step in body.get("steps", [])
                if step.get("with", {}).get("repository") == "xila-project/applications"
            ]
            if checkouts:
                with self.subTest(workflow=workflow.name):
                    self.assertEqual(set(checkouts), {"${{ env.APPLICATIONS_REVISION }}"})
                    self.assertEqual(text.count("APPLICATIONS_REVISION:"), 1)
                    revisions[workflow.name] = content["env"]["APPLICATIONS_REVISION"]
        self.assertEqual(set(revisions), {"ci.yml", "coverage.yml", "extended.yml"})
        # A change in Applications must not block a pull request of Core.
        self.assertRegex(revisions["ci.yml"], r"^[0-9a-f]{40}$")
        self.assertEqual(revisions["coverage.yml"], revisions["ci.yml"])
        # The nightly run uses `main`. A release gives the commit that it locks.
        self.assertEqual(revisions["extended.yml"], "${{ inputs.applications_ref || 'main' }}")
        extended = yaml.safe_load((ROOT / ".github/workflows/extended.yml").read_text())
        # PyYAML reads the key `on` as the boolean value true.
        reference = extended[True]["workflow_call"]["inputs"]["applications_ref"]
        self.assertEqual((reference["required"], reference["default"]), (False, "main"))

    def test_cache_restore_is_read_only_on_prs_and_matrix_modes_are_separate(self):
        for workflow in ["ci.yml", "coverage.yml", "extended.yml", "pages.yml"]:
            text = (ROOT / ".github/workflows" / workflow).read_text()
            for option in ["save-on-pull-request", "save-on-protected-branch", "save-on-workflow-dispatch"]:
                self.assertNotRegex(text, rf"{option}:\s*['\"]?true")
        for workflow, name in [("ci.yml", "abi-memory-32"), ("extended.yml", "abi-deep")]:
            self.assertRegex(job(workflow, name), r"cache-generation:.*(matrix.memory|env.CI_ABI_MEMORY)")

    def test_extended_and_pages_caches_can_be_seeded_by_trusted_main_dispatch(self):
        for workflow, names in {"extended.yml": ["coverage", "abi-deep"], "pages.yml": ["build"]}.items():
            for name in names:
                self.assertIn("save-on-workflow-dispatch: ${{ github.ref == 'refs/heads/main' }}", job(workflow, name))

    def test_mbx_key_toolchain_matches_build_toolchain(self):
        for workflow, names in {
            "ci.yml": ["host", "wasm", "abi-memory-32", "localization"],
            "extended.yml": ["coverage"],
            "pages.yml": ["build"],
        }.items():
            for name in names:
                text = job(workflow, name)
                self.assertIn("xila-project/workspace/.github/actions/setup-rust@", text)
                self.assertIn("cache-generation: v1-", text)
        self.assertIn("toolchain-task: ci:toolchain-nightly", job("extended.yml", "abi-deep"))
        self.assertIn("xila-project/workspace/.github/actions/setup-rust@", job("extended.yml", "abi-deep"))
        pins = tomllib.loads((ROOT / "mise.toml").read_text())["vars"]
        for task_name, pin in [("ci:toolchain", "rust_version"), ("ci:toolchain-nightly", "nightly_version")]:
            task = configured_tasks("ci")[task_name]
            self.assertEqual(task["tools"]["rust"], {"version": pins[pin], "profile": "minimal"})
            self.assertIn('echo "version={{ vars.' + pin + ' }}"', task["run"])

    def test_quality_does_not_enable_compilation_cache(self):
        quality = job("ci.yml", "quality")
        self.assertNotIn("XILA_MBX", quality)
        self.assertNotIn("mr-boxington-action", quality)

    def test_fuzz_night_groups_cover_every_target(self):
        targets = sorted(path.stem for path in (ROOT / "fuzz/fuzz_targets").glob("*.rs"))
        long = job("fuzz.yml", "long")
        groups = re.search(r'FUZZ_GROUPS: "(\d+)"', long)[1]
        matrix = re.search(r"(?m)^        group: \[(.*?)\]", long)[1].split(", ")
        script = configured_tasks("ci")["fuzz:run"]["run"]
        shares = []
        with tempfile.TemporaryDirectory() as directory:
            # A `cargo` that records the target of each `cargo fuzz build`.
            cargo = pathlib.Path(directory, "cargo")
            cargo.write_text('#!/bin/sh\nfor target; do :; done\necho "$target" >>"$BUILT"\n')
            cargo.chmod(0o755)
            for group in matrix:
                built = pathlib.Path(directory, f"group-{group}")
                env = os.environ | {
                    "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}",
                    "BUILT": str(built),
                    "FUZZ_BUILD_ONLY": "1",
                    "FUZZ_GROUP": group,
                    "FUZZ_GROUPS": groups,
                    "FUZZ_TARGET": "",
                }
                subprocess.run(["bash", "-c", script], cwd=ROOT, env=env, check=True, capture_output=True)
                shares.append(built.read_text().split() if built.exists() else [])
        self.assertEqual(
            sorted(sum(shares, [])), targets,
            "the night groups of fuzz.yml must run every file of fuzz/fuzz_targets once",
        )
        seconds = int(re.search(r'FUZZ_SECONDS: "(\d+)"', long)[1])
        limit = int(re.search(r"(?m)^    timeout-minutes: (\d+)$", long)[1])
        # Leave 40 minutes for the setup and the build.
        self.assertLessEqual(max(map(len, shares)) * seconds / 60 + 40, limit)

    def test_fuzzing_is_short_on_pull_requests_and_long_each_night(self):
        workflow = (ROOT / ".github/workflows/fuzz.yml").read_text()
        self.assertRegex(workflow, r'cron: "\d+ \d+ \* \* \*"')
        short, long = job("fuzz.yml", "short"), job("fuzz.yml", "long")
        self.assertIn('FUZZ_SECONDS: "5"', short)
        self.assertNotIn("matrix", short)
        self.assertNotRegex(short, r"FUZZ_(TARGET|GROUP)")
        self.assertIn('FUZZ_SECONDS: "600"', long)
        self.assertIn("github.event_name != 'pull_request'", long)

        # A pull request reads only the caches of `main`. Save one there, before
        # the run, so that a crash does not lose the build.
        save = re.search(r'- name: "Report \| Save the fuzz build"\n(.*?)(?=\n      - name: )', short, re.S)[1]
        self.assertIn("github.event_name != 'pull_request'", save)
        self.assertIn("github.ref == 'refs/heads/main'", save)
        self.assertLess(short.index("Save the fuzz build"), short.index("Run every target"))
        self.assertNotIn("actions/cache/save", long)
        keys = [re.findall(r"(?m)^          (?:restore-)?keys?: (fuzz-.*)$", text) for text in [short, long]]
        self.assertEqual(len(keys[0]), 2)
        self.assertEqual(keys[0], keys[1])

    def test_workflow_lint_includes_shellcheck_on_local_and_ci_runs(self):
        tasks = ci_config()["tasks"]
        self.assertIn("aqua:koalaman/shellcheck", tasks["ci:lint-workflows"]["tools"])

    def test_binding_build_tasks_install_rustfmt_even_with_minimal_toolchains(self):
        tasks = ci_config()["tasks"]
        for name in [
            "ci:host", "ci:wasm", "ci:localization", "ci:coverage",
            "clippy:host", "clippy:guest", "docs:host", "docs:guest",
            "ci:host-clippy", "ci:host-clippy-tls-recovery", "ci:host-wasm-clippy", "ci:host-tests",
            "ci:host-font-tests", "ci:wasm-clippy", "ci:wasm-audio-check", "ci:wasm-link-check", "ci:wasm-task-tests",
        ]:
            with self.subTest(task=name):
                rust = tasks[name]["tools"]["rust"]
                components = rust.get("components", []) if isinstance(rust, dict) else []
                self.assertIn("rustfmt", components, "wasm build scripts execute rustfmt on generated bindings")

    def test_wasm_bindgen_test_runner_matches_the_locked_wasm_bindgen_crate(self):
        """`wasm-bindgen-test-runner` must be the same version as the `wasm-bindgen` crate."""
        pinned = tomllib.loads((ROOT / "mise.toml").read_text())["vars"]["wasm_bindgen_version"]
        packages = tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
        locked = {package["version"] for package in packages if package["name"] == "wasm-bindgen"}
        self.assertEqual(locked, {pinned}, "update `wasm_bindgen_version` in mise.toml with Cargo.lock")

    def test_graphics_inttypes_shim_yields_to_a_c_library(self):
        """Hosted bare-metal toolchains (ESP-IDF, NuttX, Zephyr) ship <inttypes.h>.

        They define no __unix__, so the shim must recognise their C library instead
        (newlib, picolibc); redefining PRI* beside it fails under -Werror. A stub
        <stdint.h> stands in for the library headers, so no ESP toolchain is needed.
        """
        clang = shutil.which("clang")
        if clang is None:
            self.skipTest("clang is not installed")
        include = ROOT / "subsystems/graphics/include"
        probe = '#include <xila_inttypes.h>\n#ifdef XILA_REAL_INTTYPES\nxila_probe real\n#else\nxila_probe shim\n#endif\n'
        stdint = '#define {macro}\n#include_next <stdint.h>\n'
        library = '#include_next <stdint.h>\n#define XILA_REAL_INTTYPES 1\n#define PRId8 "hhd"\n'
        cases = [
            # (target, extra clang arguments, C library macro, expected header)
            ("riscv32-esp-espidf", [], '_NEWLIB_VERSION "4.6.0"', "real"),
            ("xtensa-esp32s3-none-elf", [], "__PICOLIBC__ 1", "real"),
            ("thumbv7em-none-eabihf", [], '_NEWLIB_VERSION "4.6.0"', "real"),
            ("wasm32-unknown-emscripten", [], None, "real"),
            ("riscv32-esp-espidf", [], None, "shim"),
            ("riscv32", [], None, "shim"),
            ("riscv32", ["-ffreestanding"], None, "shim"),
            ("riscv64", [], None, "shim"),
            ("thumbv7em-none-eabihf", ["-ffreestanding"], None, "shim"),
            ("wasm32-unknown-unknown", [], None, "shim"),
            ("wasm32-unknown-unknown", ["-ffreestanding"], None, "shim"),
        ]
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            (root / "probe.c").write_text(probe)
            for index, (target, extra, macro, expected) in enumerate(cases):
                with self.subTest(target=target, extra=extra, library=macro):
                    stubs = root / f"stubs-{index}"
                    stubs.mkdir()
                    if macro:
                        (stubs / "stdint.h").write_text(stdint.format(macro=macro))
                        (stubs / "inttypes.h").write_text(library)
                    elif expected == "real":
                        # Emscripten: musl provides <inttypes.h> and the target defines __unix__.
                        (stubs / "inttypes.h").write_text(library)
                    result = subprocess.run(
                        [clang, f"--target={target}", *extra, "-nostdlibinc", "-isystem", str(stubs), f"-I{include}",
                         "-E", "-P", str(root / "probe.c")],
                        capture_output=True, text=True,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout.strip().splitlines()[-1], f"xila_probe {expected}")

    def test_graphics_builds_for_bare_metal_arm_and_riscv(self):
        task = ci_config()["tasks"]["ci:bare-metal"]
        raw = tomllib.loads((ROOT / "mise.ci.toml").read_text())["tasks"]["ci:bare-metal"]
        for target in ("thumbv7em-none-eabihf", "riscv32imac-unknown-none-elf", "riscv32imafc-unknown-none-elf"):
            env_target = target.replace("-", "_")
            with self.subTest(target=target):
                self.assertIn(
                    f"cargo check --locked -p xila-graphics --features rendering_rgb565 --target {target}",
                    task["run"],
                )
                self.assertEqual(raw["env"][f"CC_{env_target}"], "clang")
                # The runner ships several LLVM versions; bindgen sees each one's <stdint.h>, and in
                # hosted mode the copies cancel each other out through a shared include guard.
                self.assertEqual(raw["env"][f"BINDGEN_EXTRA_CLANG_ARGS_{env_target}"], "-ffreestanding")
                self.assertIn(target, task["tools"]["rust"]["targets"])
        # The graphics build script runs the pinned Node font converter.
        self.assertEqual(raw["tools"]["node"], "{{ vars.node_version }}")

    def test_host_clippy_lints_graphics_test_targets(self):
        lint = ci_config()["tasks"]["clippy:host"]["run"]
        self.assertIn("--all-targets", lint)
        self.assertIn("-D warnings", lint)
        self.assertRegex(lint, r"--features[ =][^ ]*xila/graphics")

    def test_host_tests_install_wasi_for_nested_guest_builds(self):
        rust = ci_config()["tasks"]["ci:host-tests"]["tools"]["rust"]
        self.assertIn("wasm32-wasip1", rust.get("targets", []))

    def test_font_link_fixture_can_generate_its_ignored_lockfile(self):
        task = ci_config()["tasks"]["ci:host-font-tests"]
        self.assertNotIn("--locked", task["run"])


    def test_no_workflow_keeps_superseded_rust_caches(self):
        for workflow in ACTIVE_WORKFLOWS:
            text = workflow.read_text()
            self.assertNotIn("sccache", text.lower(), workflow.name)
            self.assertNotIn("Swatinem/rust-cache", text, workflow.name)

    def test_primary_ci_has_named_setup_and_test_steps(self):
        ci = (ROOT / '.github/workflows/ci.yml').read_text()
        for line in ci.splitlines():
            self.assertNotRegex(line, r'^      - (uses|run|env):')

    def test_a_description_edit_is_read_without_a_restart_of_ci(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("types: [opened, synchronize, reopened]\n", ci)
        bare_metal = job("ci.yml", "bare-metal")
        self.assertIn("pull-requests: read", bare_metal)
        self.assertNotIn("github.event.pull_request.body", bare_metal)

        specification = importlib.util.spec_from_file_location(
            "measure", ROOT / "tools/size_probe/measure.py"
        )
        measure = importlib.util.module_from_spec(specification)
        specification.loader.exec_module(measure)

        def check(changed, description):
            diff = subprocess.CompletedProcess([], int(changed))
            with (
                mock.patch.object(measure.subprocess, "run", return_value=diff),
                mock.patch.object(
                    measure, "pull_request_description", return_value=description
                ) as read,
            ):
                measure.check_baseline_update("base")
            return read.called

        # The description is read only when the baseline changed.
        self.assertFalse(check(False, ""))
        self.assertTrue(check(True, "Size baseline update: a new feature"))
        for description in ["", "Size baseline update: <reason>"]:
            with self.assertRaises(SystemExit):
                check(True, description)

    def test_size_gate_rejects_growth_and_stale_baselines(self):
        specification = importlib.util.spec_from_file_location(
            "measure", ROOT / "tools/size_probe/measure.py"
        )
        measure = importlib.util.module_from_spec(specification)
        specification.loader.exec_module(measure)

        baseline = {
            "default": {".text": 10000, ".rodata": 2000, ".data": 100, ".bss": 40}
        }

        def entry(text=10000, bss=40):
            return {"default": {".text": text, ".rodata": 2000, ".data": 100, ".bss": bss}}

        # Noise within FLASH_LIMIT in either direction passes.
        for text in (10000 - measure.FLASH_LIMIT, 10000, 10000 + measure.FLASH_LIMIT):
            _, failed = measure.table(entry(text=text), baseline)
            self.assertFalse(failed)

        # Flash growth beyond FLASH_LIMIT fails.
        too_big = entry(text=10000 + measure.FLASH_LIMIT + 1)
        _, failed = measure.table(too_big, baseline)
        self.assertTrue(failed)
        grown, smaller = measure.limit_failures(too_big, baseline)
        self.assertEqual(smaller, [])
        message = measure.failure_message(grown, smaller)
        self.assertIn(str(12100 + measure.FLASH_LIMIT + 1), message)

        # Flash far below the baseline fails and prints the new value.
        too_small = entry(text=10000 - measure.FLASH_LIMIT - 1)
        _, failed = measure.table(too_small, baseline)
        self.assertTrue(failed)
        grown, smaller = measure.limit_failures(too_small, baseline)
        self.assertEqual(grown, [])
        message = measure.failure_message(grown, smaller)
        self.assertIn("too large", message)
        self.assertIn(str(12100 - measure.FLASH_LIMIT - 1), message)
        self.assertIn("Size baseline update:", message)

        # Static RAM is exact: both growth and shrinkage fail.
        for bss, expect_grown in ((41, True), (39, False)):
            current = entry(bss=bss)
            _, failed = measure.table(current, baseline)
            self.assertTrue(failed)
            grown, smaller = measure.limit_failures(current, baseline)
            self.assertEqual(bool(grown), expect_grown)
            self.assertEqual(bool(smaller), not expect_grown)
            message = measure.failure_message(grown, smaller)
            self.assertIn(str(100 + bss), message)

    def test_branch_rule_names_every_job_of_primary_ci(self):
        text = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("workflow_call:", text)
        workflow = yaml.safe_load(text)
        # A list, because two jobs with one name report one check.
        checks = [(name, body) for key, body in workflow["jobs"].items() for name in check_names(key, body)]
        self.assertEqual(
            sorted(name for name, _ in checks), sorted(PULL_REQUEST_CHECKS + QUEUE_CHECKS),
            "the jobs of ci.yml changed: change the required status checks of the branch rule"
            ' "Protect main" of xila-project/core too, then PULL_REQUEST_CHECKS or QUEUE_CHECKS',
        )
        # YAML reads the key `on` as `True`. A filtered pull request never
        # reports the required checks. Without `merge_group`, the queue waits for
        # checks that never start.
        events = workflow[True]
        self.assertEqual(set(events), {"pull_request", "merge_group", "workflow_dispatch", "workflow_call"})
        self.assertEqual(set(events["pull_request"]), {"types"})
        self.assertEqual(events["merge_group"], {"types": ["checks_requested"]})
        # GitHub counts a skipped job as passed, so a required job must always
        # run in the queue: no other job that it waits for, no other condition,
        # and no failure that it hides.
        for name, body in checks:
            with self.subTest(check=name):
                self.assertNotIn("needs", body)
                self.assertNotIn("continue-on-error", body)
                if name in PULL_REQUEST_CHECKS:
                    self.assertNotIn("if", body)
                else:
                    self.assertEqual(body["if"], QUEUE_CONDITION)
                    # A skipped matrix job reports its name without the values,
                    # and the pull request waits for the expanded names.
                    self.assertNotIn("strategy", body)
            for step in body["steps"]:
                with self.subTest(check=name, step=step["name"]):
                    self.assertNotIn("continue-on-error", step)
                    # A step that reads the event or the branch can check nothing
                    # in the queue. Only the gate and a save of a cache read them.
                    if step["name"] != QUEUE_GATE and not step.get("uses", "").startswith("actions/cache/save@"):
                        self.assertNotIn("github.", step.get("if", ""))

    def run_step(self, workflow, job_key, step_name, answers, **environment):
        """Run the script of a step with a `gh` that gives one answer for each call."""
        steps = yaml.safe_load((ROOT / ".github/workflows" / workflow).read_text())["jobs"][job_key]["steps"]
        script = next(step["run"] for step in steps if step["name"] == step_name)
        with tempfile.TemporaryDirectory() as directory:
            directory = pathlib.Path(directory)
            for number, answer in enumerate(answers, 1):
                (directory / f"answer-{number}").write_text(answer)
            # An empty or missing answer is an error of the interface.
            (directory / "gh").write_text(
                '#!/bin/sh\necho call >> "$ANSWERS/calls"\ncat "$ANSWERS/answer-$(wc -l < "$ANSWERS/calls")" | grep .\n'
            )
            (directory / "sleep").write_text("#!/bin/sh\n")
            for name in ["gh", "sleep"]:
                (directory / name).chmod(0o755)
            output = directory / "output"
            result = subprocess.run(
                ["bash", "-c", script], capture_output=True, text=True,
                env=os.environ | {
                    "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}", "ANSWERS": str(directory),
                    "GITHUB_REPOSITORY": "xila-project/core", "GITHUB_OUTPUT": str(output),
                } | environment,
            )
            calls = len((directory / "calls").read_text().splitlines())
            return result, calls, output.read_text() if output.exists() else ""

    def test_quality_fails_when_the_merge_queue_is_not_active(self):
        quality = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text())["jobs"]["quality"]
        gate = next(step for step in quality["steps"] if step["name"] == QUEUE_GATE)
        self.assertEqual(gate["if"], "github.event_name == 'pull_request'")
        for answers, code, calls, text in [
            (["true"], 0, 1, ""),
            (["false"], 1, 1, "has no merge queue"),
            (["", "true"], 0, 2, "one more time"),
            (["", "false"], 1, 2, "has no merge queue"),
            (["", ""], 1, 2, "Run this job again"),
        ]:
            with self.subTest(answers=answers):
                result, count, _ = self.run_step("ci.yml", "quality", QUEUE_GATE, answers)
                self.assertEqual((result.returncode, count), (code, calls), result.stderr)
                self.assertIn(text, result.stdout)

    def test_a_commit_that_bypassed_the_queue_gets_a_full_run(self):
        steps = yaml.safe_load((ROOT / ".github/workflows/main-validation.yml").read_text())["jobs"]["start"]["steps"]
        self.assertEqual(steps[1]["if"], "github.event_name != 'push' || steps.queue.outputs.count == '0'")
        for answers, count in [(["1"], "1"), (["0"], "0"), (["", "2"], "2"), (["", ""], "0")]:
            with self.subTest(answers=answers):
                result, _, output = self.run_step(
                    "main-validation.yml", "start", steps[0]["name"], answers, GITHUB_SHA="0" * 40
                )
                self.assertEqual((result.returncode, output), (0, f"count={count}\n"), result.stderr)

    def test_main_is_not_checked_again_and_still_fills_the_caches(self):
        coverage = yaml.safe_load((ROOT / ".github/workflows/coverage.yml").read_text())
        self.assertEqual(coverage[True], {"pull_request": None, "push": {"branches": ["main"]}})
        self.assertNotIn("if", coverage["jobs"]["coverage"])

        start = (ROOT / ".github/workflows/main-validation.yml").read_text()
        self.assertRegex(start, r'cron: "\d+ \d+ \* \* \*"')
        self.assertIn("gh workflow run ci.yml --repo \"$GITHUB_REPOSITORY\" --ref main", start)

        # A cache of a queue branch is lost: only a run on `main` saves.
        for key, body in yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text())["jobs"].items():
            for step in body["steps"]:
                with self.subTest(job=key, step=step["name"]):
                    uses = step.get("uses", "")
                    self.assertFalse(uses.startswith("actions/cache@"))
                    if uses.startswith("actions/cache/save@"):
                        self.assertIn("github.ref == 'refs/heads/main'", step["if"])
                    if "/setup-rust@" in uses:
                        self.assertEqual(
                            step["with"]["save-on-workflow-dispatch"], "${{ github.ref == 'refs/heads/main' }}"
                        )

    def test_sdk_job_builds_every_target_through_pinned_tasks_and_uploads_archives(self):
        sdk = job("ci.yml", "sdk-x86-64")
        jobs = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text())["jobs"]
        packages = {
            "x86_64-unknown-linux-gnu": "ci:packages-sdk",
            "aarch64-unknown-linux-gnu": "ci:packages-sdk",
            "thumbv7em-none-eabihf": "ci:packages-sdk-arm",
            "riscv32imac-unknown-none-elf": "ci:packages-sdk-riscv",
            "riscv32imafc-unknown-none-elf": "ci:packages-sdk-riscv",
            "xtensa-esp32s3-elf": "ci:packages-sdk-xtensa",
        }
        sdk_jobs = [body for key, body in jobs.items() if key.startswith("sdk-")]
        self.assertEqual({body["env"]["XILA_SDK_TARGET"]: body["env"]["SDK_PACKAGES"] for body in sdk_jobs}, packages)
        for body in sdk_jobs:
            self.assertEqual(body["name"], f"SDK ({body['env']['XILA_SDK_TARGET']})")
            self.assertEqual(body["steps"], sdk_jobs[0]["steps"])
        self.assertNotIn("apt-get", sdk)
        steps = re.findall(r"run: (?:mise run )?(\S+)", sdk)
        self.assertEqual(steps, ['"$SDK_PACKAGES"', "ci:sdk-build", "ci:sdk-test", "ci:sdk-verify",
                                 "ci:sdk-stored-hello"])
        self.assertIn("actions/upload-artifact@v7", sdk)
        self.assertIn("target/sdk/xila-sdk-*.tar.zst", sdk)
        self.assertIn("if-no-files-found: error", sdk)
        self.assertIn("persist-credentials: false", sdk)
        shared = tomllib.loads((ROOT / "mise.toml").read_text())
        for name in ["sdk:build", "sdk:verify", "sdk:test"]:
            run = shared["tasks"][name]["run"]
            self.assertEqual(shared["tasks"][name]["tools"]["uv"], "{{ vars.uv_version }}", name)
            if name != "sdk:test":
                self.assertIn("meson=={{ vars.meson_version }}", run)
                self.assertIn("ninja=={{ vars.ninja_version }}", run)
        self.assertRegex(shared["vars"]["picolibc_sha256"], r"^[0-9a-f]{64}$")
        packages = ci_config()["bootstrap"]["packages"]
        for package in ["apt:lld", "apt:llvm", "apt:cmake", "apt:zstd"]:
            self.assertEqual(packages[package]["env"], "sdk")
        self.assertEqual(packages["apt:gcc-arm-none-eabi"]["env"], "sdk-arm")
        self.assertEqual(packages["apt:gcc-riscv64-unknown-elf"]["env"], "sdk-riscv")
        # The SDK links picolibc and only takes libgcc.a from the Arm compiler package. mise cannot
        # skip recommended packages, which would add newlib to every Arm SDK job (about a 607 MB
        # download instead of about 70.6 MB). The apt setting is system-wide and permanent, so it must
        # only be written on a GitHub Actions runner, from a dedicated env file, never from
        # [bootstrap.files] in mise.ci.toml, and only after the other SDK packages are installed.
        arm = ci_config()["tasks"]["ci:packages-sdk-arm"]
        self.assertIn("ci:packages-sdk", arm["depends"])
        self.assertNotIn("files", tomllib.loads((ROOT / "mise.ci.toml").read_text()).get("bootstrap", {}))
        script = "\n".join(line for line in arm["run"].splitlines() if not line.startswith("#"))
        self.assertEqual(script.count("bootstrap files apply"), 1)
        self.assertNotIn("-E ci bootstrap files", script)
        self.assertNotIn("--update", script)
        positions = [
            script.index('if [ "${GITHUB_ACTIONS:-}" = "true" ]; then'),
            script.index("mise -E apt-no-recommends bootstrap files apply --yes"),
            script.index("\nelse\n"),
            script.index("\nfi\n"),
            script.index("python3 tools/ci/install_packages.py ci,sdk-arm"),
        ]
        self.assertEqual(positions, sorted(positions))
        apt_files = tomllib.loads((ROOT / "mise.apt-no-recommends.toml").read_text())["bootstrap"]["files"]
        self.assertEqual(list(apt_files), ["/etc/apt/apt.conf.d/90xila-no-install-recommends"])
        self.assertEqual(
            apt_files["/etc/apt/apt.conf.d/90xila-no-install-recommends"]["content"].strip(),
            'APT::Install-Recommends "false";',
        )
        # The host job builds the example for the Linux loader test.
        self.assertIn("ci:packages-host-sdk", ci_config()["tasks"]["ci:host-tests"]["depends"])
        self.assertIn("sdk:build", configured_tasks("ci")["test:native-loader"]["depends"])

    def test_rust_sdk_keeps_the_guest_toolchain_isolated(self):
        tasks = ci_config()["tasks"]
        self.assertIn("mise run sdk:rust-example", tasks["ci:host-tests"]["run"])
        shared = tomllib.loads((ROOT / "mise.toml").read_text())
        example = shared["tasks"]["sdk:rust-example"]
        self.assertEqual(example["tools"]["rust"]["version"], "{{ vars.rust_version }}")
        self.assertIn("rustup toolchain install {{ vars.nightly_version }}", example["run"])
        self.assertIn("uv run --no-project python tools/sdk/build.py rust-example", example["run"])
        self.assertIn("runs_sdk_rust_hello --ignored --exact", example["run"])

    def test_xtensa_build_uses_pinned_toolchain_setup(self):
        xtensa = job("ci.yml", "xtensa")
        setup = "toolchain-task: ci:toolchain-xtensa"
        build = "run: mise run ci:xtensa"
        self.assertIn(setup, xtensa)
        self.assertIn(build, xtensa)
        self.assertLess(xtensa.index(setup), xtensa.index(build))
        self.assertNotIn("esp-rs/xtensa-toolchain@", xtensa)

        task = ci_config()["tasks"]["ci:toolchain-xtensa"]
        pins = tomllib.loads((ROOT / "mise.toml").read_text())["vars"]
        self.assertRegex(pins["espup_version"], r"^\d+\.\d+\.\d+$")
        self.assertRegex(pins["esp_gcc_version"], r"^\d+\.\d+\.\d+_\d{8}$")
        self.assertEqual(task["tools"]["github:esp-rs/espup"], pins["espup_version"])
        self.assertIn('--toolchain-version "{{ vars.rust_version }}.0"', task["run"])
        # Without the flag, espup asks the GitHub API for the version again.
        self.assertIn("--skip-version-parse", task["run"])
        # The later steps of the job find GCC and libclang through these files.
        self.assertIn('>> "$GITHUB_PATH"', task["run"])
        self.assertIn("LIBCLANG_PATH=%s", task["run"])
        self.assertIn('>> "$GITHUB_ENV"', task["run"])
        self.assertIn('--crosstool-toolchain-version "{{ vars.esp_gcc_version }}"', task["run"])
        # The build cache key follows the Xtensa compiler, and the Xtensa builds
        # go through the cache when the job enables it.
        self.assertIn('echo "version=esp" >> "$GITHUB_OUTPUT"', task["run"])
        build_run = ci_config()["tasks"]["ci:xtensa"]["run"]
        self.assertEqual(build_run.count("rustup run esp cargo"), 1)
        self.assertIn("rustup run esp mbx", build_run)

    def test_primary_abi_jobs_check_both_memory_modes(self):
        jobs = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text())["jobs"]
        for memory in ["memory_32", "memory_64"]:
            abi = jobs[f"abi-{memory.replace('_', '-')}"]
            self.assertEqual(abi["name"], f"ABI ({memory})")
            self.assertEqual(abi["env"]["CI_ABI_MEMORY"], memory)
            self.assertIn("mise run ci:abi", [step.get("run") for step in abi["steps"]])

    def test_localization_job_selects_catalogs_and_runs_all_locales_for_shared_changes(self):
        localization = job("ci.yml", "localization")
        self.assertIn("CI_LOCALES", localization)
        self.assertIn("mise run ci:localization", localization)
        self.assertIn('"$EVENT_NAME" != pull_request', localization)
        self.assertIn("all_locales=true", localization)
        self.assertIn("locales=(en fr es de pt-BR it pl zh-CN ja)", localization)
        self.assertIn("locales=(en)", localization)

    def test_locale_selection_handles_build_scripts_catalogs_and_unrelated_changes(self):
        localization = job("ci.yml", "localization")
        script = textwrap.dedent(re.search(
            r'(?ms)^      - name: "Setup \| Select changed locales"\n.*?^        run: \|\n(.*?)(?=^      - )',
            localization,
        )[1])
        for changed, expected in [
            ("subsystems/graphics/build.rs", "en fr es de pt-BR it pl zh-CN ja"),
            ("subsystems/graphics/build/catalogs.rs", "en fr es de pt-BR it pl zh-CN ja"),
            ("executables/clock/locales/fr.json", "en fr"),
            ("executables/clock/locales/zh-CN.json", "en zh-CN"),
            ("executables/clock/locales/ja.json", "en ja"),
            ("readme.md", ""),
        ]:
            with self.subTest(changed=changed), tempfile.TemporaryDirectory() as directory:
                def git(*args, **kwargs):
                    return subprocess.check_output(["git", *args], cwd=directory, text=True, **kwargs).strip()

                git("init", "--quiet")
                base = git("hash-object", "-w", "-t", "tree", "--stdin", input="")
                path = pathlib.Path(directory) / changed
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("fixture\n")
                git("add", "--", changed)
                head = git("write-tree")
                output = pathlib.Path(directory) / "github-output"
                subprocess.run(["bash", "-c", script], cwd=directory, check=True, capture_output=True, text=True, env=os.environ | {
                    "EVENT_NAME": "pull_request", "BASE_SHA": base, "HEAD_SHA": head, "GITHUB_OUTPUT": str(output),
                })
                result = dict(line.split("=", 1) for line in output.read_text().splitlines())
                self.assertEqual(result["value"], expected)
                self.assertEqual(result["run-check"], "true" if expected else "false")

    def test_extended_validation_is_reusable_and_checks_all_deep_modes(self):
        extended = (ROOT / ".github/workflows/extended.yml").read_text()
        self.assertIn("workflow_call:", extended)
        self.assertIn("schedule:", extended)
        self.assertIn("workflow_dispatch:", extended)
        for name in ["coverage", "abi-deep", "release-gate"]:
            with self.subTest(job=name):
                self.assertRegex(extended, rf"(?m)^  {re.escape(name)}:")
        tasks = ci_config()["tasks"]
        deep_task = tasks["ci:abi-coverage"]["run"] + tasks["ci:abi-miri-cross"]["run"]
        minimum = tomllib.loads((ROOT / "mise.toml").read_text())["vars"]["abi_coverage_minimum"]
        self.assertEqual(minimum, "90")
        self.assertIn("--fail-under-lines {{ vars.abi_coverage_minimum }}", deep_task)
        self.assertIn("--fail-under-functions {{ vars.abi_coverage_minimum }}", deep_task)
        self.assertIn("i686-unknown-linux-gnu", deep_task)
        self.assertIn("powerpc-unknown-linux-gnu", deep_task)
        self.assertIn("validated-sha", extended)





    def test_pages_follows_main_and_builds_without_incremental_restoration(self):
        pages = (ROOT / ".github/workflows/pages.yml").read_text()
        self.assertEqual(yaml.safe_load(pages)[True], {"push": {"branches": ["main"]}, "workflow_dispatch": None})
        self.assertNotIn("xila-project/platforms/.github/workflows/demo.yml@", pages)
        self.assertNotIn("platform-demonstrations", pages)
        self.assertNotIn("pages/demonstrations/", pages)
        self.assertIn("mise run docs:host", pages)
        self.assertNotIn("mise run docs:guest", pages)
        self.assertIn("actions/upload-pages-artifact", pages)
        self.assertIn("actions/deploy-pages", pages)
        for old in ["listWorkflowRunArtifacts", "incremental=true"]:
            with self.subTest(old=old):
                self.assertNotIn(old, pages)




    def test_benchmark_workflows_are_not_present(self):
        self.assertFalse((ROOT / ".github/workflows/benchmarks.yml").exists())
        self.assertFalse((ROOT / ".github/workflows/cache-benchmark.yml").exists())

    def test_ci_task_groups_and_quality_environment_are_defined(self):
        config = ci_config()
        shared = tomllib.loads((ROOT / "mise.toml").read_text())["tasks"]
        self.assertFalse([name for name in shared if name.startswith("ci:") or name == "pages:build"])
        self.assertNotIn("install-nightly", shared)
        self.assertNotIn("install-nightly", config["tasks"])
        for task in [
            "ci:host",
            "ci:wasm",
            "ci:abi",
            "ci:localization",
            "ci:coverage",
            "ci:abi-deep",
        ]:
            with self.subTest(task=task):
                self.assertIn(task, config["tasks"])
                self.assertIn("run", config["tasks"][task])

        ci = ci_config()
        task_tools = {name: task.get("tools", {}) for name, task in ci["tasks"].items()}
        self.assertIn("rustfmt", task_tools["ci:format-rust"]["rust"]["components"])
        self.assertEqual(task_tools["ci:format-toml"]["taplo"], "0.10.0")
        self.assertEqual(task_tools["ci:lint-workflows"]["aqua:rhysd/actionlint"], "1.7.12")
        self.assertIn("clippy", task_tools["ci:host"]["rust"]["components"])

    def test_mise_configuration_pins_project_toolchains_and_core_tasks(self):
        config = tomllib.loads((ROOT / "mise.toml").read_text())
        self.assertNotIn("tools", config)
        self.assertNotIn("XILA_RUST_TOOLCHAIN", config.get("env", {}))
        self.assertNotIn("XILA_NIGHTLY_TOOLCHAIN", config.get("env", {}))
        for task in ["check:host", "check:guest", "localization:check"]:
            with self.subTest(task=task):
                self.assertIn(task, config["tasks"])

    def test_mise_manages_nightly_components_and_toolchain_selection(self):
        ci_text = (ROOT / "mise.ci.toml").read_text()
        tasks = ci_config()["tasks"]
        self.assertNotIn("rustup toolchain install", ci_text)
        self.assertNotIn("XILA_NIGHTLY_TOOLCHAIN", ci_text)
        for name in ["ci:abi-deep"]:
            rust = tasks[name]["tools"]["rust"]
            self.assertEqual(rust["version"], "nightly-2026-10-12")
            self.assertTrue({"miri", "rust-src"} <= set(rust["components"]))
            self.assertTrue({"i686-unknown-linux-gnu", "powerpc-unknown-linux-gnu"} <= set(rust["targets"]))
        self.assertIn("llvm-tools-preview", tasks["ci:abi-deep"]["tools"]["rust"]["components"])
        self.assertNotIn("cargo +", tasks["ci:abi-deep"]["run"])

    def test_development_mise_environment_is_default_with_task_scoped_mbx(self):
        default = tomllib.loads((ROOT / ".miserc.toml").read_text())
        self.assertEqual(default["env"], ["development"])
        development = tomllib.loads((ROOT / "mise.development.toml").read_text())
        self.assertNotIn("tools", development)
        tasks = configured_tasks("development")
        for name in ["check:host", "check:guest", "clippy:host", "clippy:guest", "build:cargo"]:
            with self.subTest(task=name):
                self.assertTrue(tasks[name]["tools"]["rust"]["mr_boxington"])
                self.assertIn("mr-boxington", tasks[name]["tools"])
        self.assertIn("aqua:taiki-e/cargo-llvm-cov", tasks["coverage:host"]["tools"])

    def test_developer_setup_documents_optional_task_tool_preinstall(self):
        readme = (ROOT / "readme.md").read_text()
        self.assertIn("mise install --include-task-tools", readme)
        self.assertNotIn("mise run install-nightly", readme)

    def test_ci_environment_keeps_tools_scoped_to_individual_tasks(self):
        ci = ci_config()
        self.assertNotIn("tools", ci)
        task_tools = {name: task["tools"] for name, task in ci["tasks"].items() if "tools" in task}
        self.assertIn("taplo", task_tools["ci:format-toml"])
        self.assertIn("rust", task_tools["ci:host"])
        self.assertIn("wasm32-wasip1", task_tools["ci:wasm"]["rust"]["targets"])
        self.assertIn("aqua:taiki-e/cargo-llvm-cov", task_tools["ci:coverage"])
        # mise.apt-no-recommends.toml only holds a system file that ci:packages-sdk-arm writes on GitHub runners.
        self.assertEqual(
            {"mise.apt-no-recommends.toml", "mise.ci.toml", "mise.development.toml"},
            {path.name for path in ROOT.glob("mise.*.toml")},
        )

        for workflow in ACTIVE_WORKFLOWS:
            if "MISE_ENV:" in workflow.read_text():
                self.assertRegex(workflow.read_text(), r"(?m)^\s+MISE_ENV: ci$", workflow.name)

    def test_ci_native_package_sets_are_scoped_to_build_environments(self):
        config = tomllib.loads((ROOT / "mise.ci.toml").read_text())
        self.assertIn("packages", config.get("bootstrap", {}))
        packages = config["bootstrap"]["packages"]
        for package in ["clang", "mold"]:
            self.assertEqual(packages[f"apt:{package}"]["env"], "ci")
        for package in ["pkg-config", "libudev-dev", "libxkbcommon-dev", "libwayland-dev", "libx11-dev", "libxkbcommon-x11-dev"]:
            self.assertEqual(packages[f"apt:{package}"]["env"], "host")
        self.assertEqual(packages["apt:time"]["env"], "benchmark")
        development = tomllib.loads((ROOT / "mise.development.toml").read_text())
        self.assertEqual(development["bootstrap"]["packages"]["apt:libasound2-dev"], "latest")

    def test_ci_native_packages_are_task_scoped_not_applied_by_quality(self):
        workflows = "\n".join(path.read_text() for path in ACTIVE_WORKFLOWS)
        self.assertNotIn("apt-get", workflows)
        tasks = ci_config()["tasks"]
        # Every package set goes through the one bounded helper (core#792), never straight to mise or apt.
        for name, environment in {
            "ci:packages-linker": "ci",
            "ci:packages-host": "ci,host",
            "ci:packages-host-sdk": "ci,host,sdk",
            "ci:packages-sdk": "ci,sdk",
            "ci:packages-sdk-riscv": "ci,sdk,sdk-riscv",
            "ci:packages-benchmark": "ci,host,benchmark",
        }.items():
            self.assertIn(name, tasks)
            self.assertEqual(tasks[name]["run"], f"python3 tools/ci/install_packages.py {environment}")
        for name, task in tasks.items():
            if name.startswith("ci:packages-"):
                commands = "\n".join(line for line in task["run"].splitlines() if not line.lstrip().startswith("#"))
                with self.subTest(task=name):
                    self.assertIn("python3 tools/ci/install_packages.py ", commands)
                    self.assertNotIn("bootstrap packages apply", commands)
                    self.assertNotIn("apt-get", commands)
        # The loader tests in the coverage run link libraries with LLD.
        for name in ["ci:host", "ci:coverage"]:
            self.assertIn("ci:packages-host-sdk", tasks[name]["depends"])
        self.assertIn("ci:packages-host", tasks["ci:localization"]["depends"])
        for name in ["ci:wasm", "ci:abi", "ci:abi-deep"]:
            self.assertIn("ci:packages-linker", tasks[name]["depends"])
        for name in ["ci:format-rust", "ci:format-toml", "ci:quality-js", "ci:lint-workflows"]:
            self.assertFalse(tasks[name].get("depends"), name)
        self.assertNotIn("bootstrap packages apply", job("ci.yml", "quality"))
        self.assertNotIn("ci:packages-", job("ci.yml", "quality"))

    def test_build_jobs_install_native_packages_in_one_bounded_setup_step(self):
        # Packages install once, in a named step with its own time limit, before the first build
        # step; the build tasks' package dependencies then find them installed and do nothing.
        expected = {
            "verification": "ci:packages-linker",
            "host": "ci:packages-host-sdk",
            "bare-metal": "ci:packages-host",
            "wasm": "ci:packages-linker",
            "abi-memory-32": "ci:packages-linker",
            "localization": "ci:packages-host",
        }
        for name, task in expected.items():
            with self.subTest(job=name):
                steps = re.findall(r'- name: "([^"]+)"\n(.*?)(?=\n      - name: |\Z)', job("ci.yml", name), re.S)
                names = [step for step, _ in steps]
                self.assertEqual(names.count("Setup | Native packages"), 1)
                body = dict(steps)["Setup | Native packages"]
                self.assertIn("timeout-minutes: 15", body)
                self.assertIn(f"run: mise run {task}", body)
                first_build = next(index for index, step in enumerate(names) if not step.startswith("Setup | "))
                self.assertLess(names.index("Setup | Native packages"), first_build)
        sdk_packages = re.search(r'- name: "Setup \| SDK build packages"\n(.*?)\n      - name: ', job("ci.yml", "sdk-x86-64"), re.S)[1]
        # The Arm SDK runs the bounded helper twice, so its step allows both budgets.
        self.assertIn("timeout-minutes: 25", sdk_packages)

    def test_mise_multiline_ci_tasks_run_with_bash(self):
        tasks = ci_config()["tasks"]
        for name in ["ci:host", "ci:wasm", "ci:localization", "ci:abi-deep"]:
            with self.subTest(task=name):
                self.assertEqual(tasks[name].get("shell"), "bash -c")
        ci_tasks = ci_config()["tasks"]

    def test_github_actions_use_version_tags_instead_of_commit_shas(self):
        for workflow in ACTIVE_WORKFLOWS:
            for line_number, line in enumerate(workflow.read_text().splitlines(), 1):
                if ("uses:" in line and "xila-project/platforms/.github/workflows/" not in line
                        and "xila-project/workspace/.github/workflows/" not in line
                        and "xila-project/workspace/.github/actions/setup-rust@" not in line):
                    with self.subTest(workflow=workflow.name, line=line_number):
                        self.assertNotRegex(line, r"uses:\s+[^\s]+@[0-9a-f]{40}\b")

    def test_host_test_suites_use_pinned_nextest_and_run_doctests(self):
        pins = tomllib.loads((ROOT / "mise.toml").read_text())["vars"]
        expected_nextest = f"cargo-nextest-{pins['nextest_version']}"
        tasks = configured_tasks("ci")
        for name, requires_doctests in [
            ("ci:host-tests", True),
            ("ci:firmware", True),
            ("ci:profiling-task-tests", False),
            ("ci:host-font-tests", True),
            ("ci:abi", True),
            ("ci:localization", True),
            ("test:native-loader", True),
            ("test:graphics-pool", True),
            ("test:fonts", True),
            ("test:workspace", True),
        ]:
            with self.subTest(task=name):
                task = tasks[name]
                self.assertEqual(task["tools"]["github:nextest-rs/nextest"], expected_nextest)
                self.assertIn("cargo nextest run", task["run"])
                if requires_doctests:
                    self.assertRegex(task["run"], r"cargo test [^\n]*--doc")

    def test_setup_rust_pins_current_workspace_revision_across_workflows(self):
        expected_ref = "3b8f009688cb47f14a85048f8174f4cc225a47c5"
        refs = []
        for workflow in ["ci.yml", "coverage.yml", "extended.yml", "pages.yml"]:
            text = (ROOT / ".github/workflows" / workflow).read_text()
            refs.extend(re.findall(r"xila-project/workspace/\.github/actions/setup-rust@([0-9a-f]{40})", text))
        self.assertTrue(refs)
        self.assertEqual(set(refs), {expected_ref})

    def test_each_workspace_member_declares_an_spdx_licence_expression(self):
        workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]
        spdx = re.compile(r"[A-Za-z0-9.+-]+(?: (?:AND|OR|WITH) [A-Za-z0-9.+-]+)*")
        members = [member for pattern in workspace["members"] for member in ROOT.glob(pattern)]
        self.assertTrue(members)
        for member in members:
            with self.subTest(member=member.relative_to(ROOT).as_posix()):
                package = tomllib.loads((member / "Cargo.toml").read_text())["package"]
                licence = package.get("license")
                if licence == {"workspace": True}:
                    licence = workspace["package"].get("license")
                self.assertTrue(spdx.fullmatch(licence or ""), licence)

if __name__ == "__main__":
    unittest.main()
