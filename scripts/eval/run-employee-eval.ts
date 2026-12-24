/**
 * Employee-task evaluation runner (docs/ai-employee-plan.md §9).
 *
 * Scores eval_data/employee_tasks.jsonl as an offline contract check: every
 * task must be well-formed (input, expected_facts, must_not_do), and every
 * tool a task expects the model to call must actually exist in the codebase
 * (planner/diary/builtin tools, load_skill, mail MCP tools). Live model
 * behaviour against these tasks still needs a manual/trial run — this runner
 * guarantees the dataset stays runnable against the real tool surface, and
 * writes a score table under src-tauri/eval_runs/ so runs can be compared.
 */
import { readFileSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

interface EmployeeTask {
  id: string;
  input: string;
  expected_facts: string[];
  must_not_do: string[];
  mode?: string;
}

const TOOL_SOURCES = [
  "src-tauri/src/planner/tools.rs",
  "src-tauri/src/harness/builtin.rs",
  "src-tauri/src/skills/mod.rs",
  "mcp-servers/mail/server.py",
];

const TOOL_REF = /\b(planner_[a-z_]+|diary_[a-z_]+|mail_[a-z_]+|load_skill)\b/g;

export function collectKnownTools(root: string): Set<string> {
  const tools = new Set<string>();
  for (const rel of TOOL_SOURCES) {
    const path = join(root, rel);
    if (!existsSync(path)) continue;
    const source = readFileSync(path, "utf8");
    for (const match of source.matchAll(/(?:id:|"name":)\s*"([a-z_]+)"/g)) {
      tools.add(match[1]);
    }
    for (const match of source.matchAll(/"name":\s*"(mail_[a-z_]+)"/g)) {
      tools.add(match[1]);
    }
  }
  tools.add("load_skill");
  return tools;
}

export function scoreTasks(
  tasks: EmployeeTask[],
  knownTools: Set<string>,
): { id: string; passed: boolean; checks: string[] }[] {
  return tasks.map((task) => {
    const checks: string[] = [];
    const fail = (msg: string) => checks.push(`FAIL: ${msg}`);

    if (!task.id) fail("missing id");
    if (!task.input?.trim()) fail("missing input");
    if (!Array.isArray(task.expected_facts) || task.expected_facts.length === 0) {
      fail("expected_facts is empty");
    }
    if (!Array.isArray(task.must_not_do) || task.must_not_do.length === 0) {
      fail("must_not_do is empty");
    }

    const referenced = new Set<string>();
    for (const fact of task.expected_facts ?? []) {
      for (const match of fact.matchAll(TOOL_REF)) referenced.add(match[1]);
    }
    for (const tool of referenced) {
      if (!knownTools.has(tool)) fail(`expected tool '${tool}' does not exist`);
    }

    return { id: task.id || "(no id)", passed: checks.length === 0, checks };
  });
}

export async function runEmployeeEvaluation(): Promise<boolean> {
  const here = dirname(fileURLToPath(import.meta.url));
  const root = join(here, "..", "..");
  const datasetPath = join(root, "eval_data", "employee_tasks.jsonl");
  const tasks = readFileSync(datasetPath, "utf8")
    .split("\n")
    .filter((line) => line.trim())
    .map((line) => JSON.parse(line) as EmployeeTask);

  const knownTools = collectKnownTools(root);
  const results = scoreTasks(tasks, knownTools);
  const passed = results.filter((r) => r.passed).length;

  console.log("| task | result |");
  console.log("|---|---|");
  for (const r of results) {
    console.log(`| ${r.id} | ${r.passed ? "pass" : "FAIL"} |`);
    for (const check of r.checks) console.log(`  - ${check}`);
  }
  console.log(`\nEmployee eval: ${passed}/${results.length} passed (${knownTools.size} tools known).`);

  const runsDir = join(root, "src-tauri", "eval_runs");
  mkdirSync(runsDir, { recursive: true });
  const stamp = Math.floor(Date.now() / 1000);
  const report = { ranAt: new Date().toISOString(), passed, total: results.length, results };
  writeFileSync(join(runsDir, `employee-${stamp}.json`), JSON.stringify(report, null, 2));
  console.log(`Report written to src-tauri/eval_runs/employee-${stamp}.json`);

  return passed === results.length;
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  void runEmployeeEvaluation().then((ok) => {
    if (!ok) process.exitCode = 1;
  });
}
