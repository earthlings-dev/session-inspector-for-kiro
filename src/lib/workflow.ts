import type { WorkflowNode, WorkflowRun, Workspace } from "../App";
import type { SessionWorkflowContext } from "../components/SessionView";

/** Every node of the run's tree, depth-first in display order. */
export function flattenNodes(nodes: WorkflowNode[]): WorkflowNode[] {
  return nodes.flatMap((n) => [n, ...flattenNodes(n.children)]);
}

/** Leaf nodes (steps, and groups with no children yet) — what "step N of M"
 * counts. */
export function leafNodes(nodes: WorkflowNode[]): WorkflowNode[] {
  return nodes.flatMap((n) => (n.children.length ? leafNodes(n.children) : [n]));
}

export function runSessionIds(run: WorkflowRun): Set<string> {
  const ids = new Set<string>();
  for (const n of flattenNodes(run.steps)) if (n.sessionId) ids.add(n.sessionId);
  return ids;
}

export function isCompleted(status: string | null): boolean {
  return status === "completed" || status === "succeeded" || status === "success";
}

/** Kiro's status as display text ("in_progress" -> "In progress"). */
export function statusLabel(status: string | null): string {
  if (!status) return "";
  const s = status.replace(/_/g, " ");
  return s.charAt(0).toUpperCase() + s.slice(1);
}

export function nodeDuration(n: WorkflowNode): number | null {
  return n.startedAt != null && n.endedAt != null && n.endedAt > n.startedAt ? n.endedAt - n.startedAt : null;
}

/** Preserve the first matching parent and run, even across workspace boundaries. */
export function workflowIndex(workspaces: Workspace[]) {
  const parents = new Map<string, SessionWorkflowContext["parent"]>();
  const steps = new Map<string, SessionWorkflowContext>();
  for (const ws of workspaces) {
    for (const session of ws.sessions) {
      if (!parents.has(session.id)) parents.set(session.id, { workspaceId: ws.id, title: session.title });
    }
  }
  for (const ws of workspaces) {
    for (const run of ws.workflows ?? []) {
      const parent = run.parentSessionId ? (parents.get(run.parentSessionId) ?? null) : null;
      const context = { run, workspaceId: ws.id, parent };
      for (const id of runSessionIds(run)) {
        if (!steps.has(id)) steps.set(id, context);
      }
    }
  }
  return steps;
}
