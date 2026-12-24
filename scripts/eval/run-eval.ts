/**
 * Evaluation entry point. The employee-task contract check lives in
 * run-employee-eval.ts; this script delegates to it so there is one runner.
 * (Retrieval-quality scoring stays in the Rust `rag_eval` bin against
 * eval_data/golden.jsonl.)
 */
import { runEmployeeEvaluation } from "./run-employee-eval";
import { pathToFileURL } from "node:url";

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  void runEmployeeEvaluation().then((ok) => {
    if (!ok) process.exitCode = 1;
  });
}

export { runEmployeeEvaluation };
