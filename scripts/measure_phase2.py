#!/usr/bin/env python3
"""Mesure la baisse des tokens d'entrée de la phase 2.

Deux mesures :

1. **Déterministe** (toujours, hors réseau) : les mêmes 10 actions scriptées,
   provider `mock` + `APLIX_ESTIMATE_TOKENS=1`, qui remplace l'usage par la
   taille réelle de la requête. Seuls les réducteurs changent entre les deux
   configurations, donc l'écart mesure exactement leur effet.
2. **Live** (`--live`, coûte des tokens) : 10 tâches naturelles sur le même
   workspace avec le vrai provider, pour observer le cache dans `usage`.

Usage :
  scripts/measure_phase2.py                # déterministe
  APLIX_API_KEY=… scripts/measure_phase2.py --live
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import textwrap
import time
from pathlib import Path

# (prompt, tool name, args) — the same 10 actions in both configurations.
SCRIPTED = [
    ("lis le fichier src/big.rs", "read", {"path": "src/big.rs"}),
    ("affiche le contenu de src/big.rs", "bash", {"command": "cat src/big.rs"}),
    ("lance `cargo test`", "bash", {"command": "cargo test"}),
    ("lance `cargo build`", "bash", {"command": "cargo build"}),
    ("cherche `fn test_`", "search", {"pattern": "fn test_"}),
    ("lance `git diff`", "bash", {"command": "git diff"}),
    ("lance `git status`", "bash", {"command": "git status"}),
    ("liste src", "list", {"path": "src", "depth": 2}),
    ("lis README.md", "read", {"path": "README.md"}),
    ("affiche le contenu de src/tests.rs", "bash", {"command": "cat src/tests.rs"}),
]

LIVE_TASKS = [
    "liste les fichiers du projet",
    "cherche toutes les occurrences de `fn test_` et donne leur nombre",
    "lis le fichier src/big.rs et dis combien de fonctions il contient",
    "lance `cargo test` et donne le nombre exact de tests en échec",
    "lance `cargo build` et résume les avertissements du compilateur",
    "lance `git status` et dis quels fichiers ont changé",
    "lance `git diff` et résume les modifications",
    "lance `seq 1 30000` et donne la dernière ligne",
    "cherche les TODO du projet et liste-les",
    "lis README.md et résume-le en une phrase",
]


def build_workspace(root: Path) -> None:
    (root / "src").mkdir(parents=True)
    (root / "Cargo.toml").write_text(
        textwrap.dedent(
            """\
            [package]
            name = "demo"
            version = "0.1.0"
            edition = "2021"

            [lib]
            path = "src/lib.rs"
            """
        )
    )
    big = ["// gros fichier de démonstration"]
    for i in range(900):
        big.append(f"pub fn fonction_{i}(value: u64) -> u64 {{ value.wrapping_add({i}) }}")
    (root / "src/big.rs").write_text("\n".join(big) + "\n")

    tests = []
    for i in range(900):
        tests.append(
            f"""\
#[test]
fn test_{i}() {{
    assert_eq!(crate::big::fonction_{i}(1), 1u64.wrapping_add({i}));
}}
"""
        )
    tests.append('#[test]\nfn test_race() {\n    assert_eq!(1, 2, "la course est perdue");\n}\n')
    tests.append('#[test]\nfn test_permission() {\n    assert!(false, "permission refusée");\n}\n')
    (root / "src/tests.rs").write_text("".join(tests))
    (root / "src/lib.rs").write_text(
        "pub mod big;\n#[cfg(test)]\nmod tests;\n\n// TODO: documenter l'API\n"
        "pub fn add(a: u64, b: u64) -> u64 { a + b }\n// TODO: ajouter des tests de propriété\n"
    )
    (root / "README.md").write_text("# Demo\n\nPetit crate généré pour mesurer les tokens.\n")
    subprocess.run(["git", "init", "-q"], cwd=root, check=True)
    subprocess.run(["git", "add", "-A"], cwd=root, check=True)
    subprocess.run(
        ["git", "-c", "user.email=bench@example.com", "-c", "user.name=bench", "commit", "-qm", "init"],
        cwd=root,
        check=True,
    )
    with (root / "src/lib.rs").open("a") as handle:
        handle.write("// modification non commitée\n")
    # A large uncommitted diff so `git diff` itself needs the diff reducer.
    with (root / "src/big.rs").open("a") as handle:
        for i in range(400):
            handle.write(f"// ligne non commitée {i} : détail de revue pour le diff\n")


def run_once(binary, workspace, env, args, timeout):
    started = time.time()
    result = subprocess.run(
        [
            binary,
            "-p",
            args["prompt"],
            "--provider",
            args["provider"],
            "--mode",
            "yolo",
            "--json",
        ],
        cwd=workspace,
        env=env,
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    usage = {"input": 0, "output": 0, "cached": 0, "steps": 0}
    for line in result.stdout.splitlines():
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            continue
        if event.get("type") == "turn_end":
            usage["steps"] += event.get("steps", 0)
            for key in ("input", "output", "cached"):
                usage[key] += event.get("usage", {}).get(key, 0)
    usage["seconds"] = time.time() - started
    usage["ok"] = result.returncode == 0
    if result.returncode != 0:
        print(f"    échec ({result.returncode}): {result.stderr.strip()[:200]}", file=sys.stderr)
    return usage


def base_env(workdir, tag, api):
    env = os.environ.copy()
    env.update(
        {
            "APLIX_DATA_DIR": str(workdir / "data" / tag),
            "APLIX_CACHE_DIR": str(workdir / "cache" / tag),
            "APLIX_CONFIG_DIR": str(workdir / "cache" / tag / "config"),
            "APLIX_MODEL": api["model"],
        }
    )
    if api.get("base_url"):
        env["APLIX_BASE_URL"] = api["base_url"]
    return env


def run_scripted(binary, workspace, workdir, api, timeout, report):
    rows = []
    for name, extra in (
        ("phase 1 (avant)", {"APLIX_NO_REDUCE": "1", "APLIX_NO_CACHE": "1"}),
        ("phase 2 (après)", {}),
    ):
        print(f"--- déterministe · {name}")
        for index, (prompt, tool, args) in enumerate(SCRIPTED, start=1):
            script = workdir / f"script-{index}-{name.replace(' ', '-')}.json"
            script.write_text(
                json.dumps(
                    {
                        "steps": [
                            {"text": "", "tool_calls": [{"name": tool, "args": args}]},
                            {"text": "fini"},
                        ]
                    }
                )
            )
            env = base_env(workdir, f"scripted-{index}-{name.replace(' ', '-')}", api)
            env.update({"APLIX_PROVIDER": "mock", "APLIX_MOCK_SCRIPT": str(script)})
            env.update(extra)
            env["APLIX_ESTIMATE_TOKENS"] = "1"
            stats = run_once(
                binary,
                workspace,
                env,
                {"provider": "mock", "prompt": prompt},
                timeout,
            )
            rows.append((name, prompt, stats))
            print(f"  {index:2}. {stats['input']:>7} in  {stats['steps']} étapes  {prompt[:45]}")

    before = sum(s["input"] for name, _, s in rows if name.startswith("phase 1"))
    after = sum(s["input"] for name, _, s in rows if name.startswith("phase 2"))
    gain = (before - after) / before * 100 if before else 0.0

    report += [
        "## Mesure déterministe (hors réseau)",
        "",
        "Mêmes 10 actions scriptées, provider `mock` avec `APLIX_ESTIMATE_TOKENS=1` : l'usage",
        "remplacé par la taille réelle de la requête. Seuls les réducteurs changent.",
        "",
        "| # | Action | tokens in (avant) | tokens in (après) |",
        "|---|---|---:|---:|",
    ]
    for index, ((_, prompt, _), (_, _, after_stats)) in enumerate(
        zip(rows[: len(SCRIPTED)], rows[len(SCRIPTED):]), start=1
    ):
        before_stats = rows[index - 1][2]
        report.append(
            f"| {index} | {prompt} | {before_stats['input']} | {after_stats['input']} |"
        )
    report += [
        "",
        f"**Total** : {before} → {after} tokens d'entrée, soit **{gain:.1f} %** de baisse.",
        "",
    ]
    print(f"\nDéterministe: {before} -> {after} ({gain:.1f} %)")
    return report


def run_live(binary, workspace, workdir, api, timeout, report):
    before_total = after_total = cached_total = 0
    live_rows = []
    for name, extra in (
        ("phase 1 (avant)", {"APLIX_NO_REDUCE": "1", "APLIX_NO_CACHE": "1"}),
        ("phase 2 (après)", {}),
    ):
        print(f"--- live · {name}")
        for index, task in enumerate(LIVE_TASKS, start=1):
            env = base_env(workdir, f"live-{index}-{name.replace(' ', '-')}", api)
            if api.get("api_key"):
                env["APLIX_API_KEY"] = api["api_key"]
            env.update(extra)
            stats = run_once(
                binary,
                workspace,
                env,
                {"provider": api["provider"], "prompt": task},
                timeout,
            )
            live_rows.append((name, task, stats))
            print(f"  {index:2}. {stats['input']:>7} in  {stats['cached']:>6} cached  {task[:45]}")
    before = sum(s["input"] for name, _, s in live_rows if name.startswith("phase 1"))
    after = sum(s["input"] for name, _, s in live_rows if name.startswith("phase 2"))
    cached = sum(s["cached"] for name, _, s in live_rows if name.startswith("phase 2"))
    gain = (before - after) / before * 100 if before else 0.0
    report += [
        "## Mesure live (vrai provider)",
        "",
        f"Provider `{api['provider']}`, modèle `{api['model']}`, 10 tâches naturelles. Le modèle",
        "choisit librement ses outils : la variance porte surtout sur le nombre d'étapes.",
        "",
        "| # | Tâche | tokens in (avant) | tokens in (après) | cached (après) |",
        "|---|---|---:|---:|---:|",
    ]
    for index in range(len(LIVE_TASKS)):
        report.append(
            f"| {index + 1} | {LIVE_TASKS[index]} | {live_rows[index][2]['input']} | "
            f"{live_rows[len(LIVE_TASKS) + index][2]['input']} | {live_rows[len(LIVE_TASKS) + index][2]['cached']} |"
        )
    report += [
        "",
        f"**Total** : {before} → {after} tokens d'entrée ({gain:.1f} %), {cached} tokens servis par le cache.",
        "",
        "> Un modèle qui choisit librement ses outils introduit de la variance (tâche 8 : le",
        "> refus de permission change le nombre d'étapes). La mesure déterministe isole l'effet",
        "> des réducteurs ; le cache est visible dans `usage.cached`.",
        "",
    ]
    print(f"Live: {before} -> {after} ({gain:.1f} %), cached={cached}")
    return report


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--provider", default=os.environ.get("APLIX_BENCH_PROVIDER", "openai"))
    parser.add_argument("--model", default=os.environ.get("APLIX_MODEL", "auto"))
    parser.add_argument("--binary", default="target/debug/aplix")
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--report", default="docs/10-mesure-phase2.md")
    parser.add_argument("--live", action="store_true", help="ajoute la mesure avec le vrai provider")
    args = parser.parse_args()

    root = Path(__file__).resolve().parent.parent
    binary = str((root / args.binary).resolve())
    if not Path(binary).is_file():
        print(f"binaire introuvable: {binary} (cargo build -p aplix-code-cli)", file=sys.stderr)
        return 2

    api = {
        "provider": args.provider,
        "model": args.model,
        "api_key": os.environ.get("APLIX_API_KEY"),
        "base_url": os.environ.get("APLIX_BASE_URL"),
    }
    workdir = Path(tempfile.mkdtemp(prefix="aplix-bench-"))
    workspace = workdir / "demo"
    build_workspace(workspace)

    report = [
        "# 10 — Mesure phase 2 : tokens d'entrée",
        "",
        f"Mesure du {time.strftime('%Y-%m-%d')}. Même workspace, mêmes tâches, deux configurations :",
        "",
        "- **phase 1 (avant)** : `APLIX_NO_REDUCE=1 APLIX_NO_CACHE=1` (sorties brutes, pas de cache).",
        "- **phase 2 (après)** : six réducteurs, cache de préfixe, compaction par défaut.",
        "",
    ]
    report = run_scripted(binary, workspace, workdir, api, args.timeout, report)
    if args.live:
        if not api["api_key"] and api["provider"] != "ollama":
            print("APLIX_API_KEY requis pour --live", file=sys.stderr)
            return 2
        report = run_live(binary, workspace, workdir, api, args.timeout, report)

    (root / args.report).write_text("\n".join(report) + "\n")
    print(f"Rapport: {root / args.report}")
    shutil.rmtree(workdir, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
