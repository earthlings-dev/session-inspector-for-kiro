/** Render a safe Markdown subset as text and typed DOM elements. Session content never supplies HTML, active links, or remote resources. */
import { createSignal, For } from "solid-js";
import { tableOrder, type Columns } from "./Table";
import { Check, Copy } from "@lucide/solid";

export async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const input = document.createElement("textarea");
    input.value = text;
    input.style.position = "fixed";
    input.style.opacity = "0";
    document.body.appendChild(input);
    input.select();
    document.execCommand("copy");
    input.remove();
  }
}
export function CopyText(props: { text: string; label: string }) {
  const [copied, setCopied] = createSignal(false);
  return (
    <button
      class="icon"
      title={props.label}
      aria-label={props.label}
      onClick={() =>
        void copyText(props.text).then(() => {
          setCopied(true);
          setTimeout(() => setCopied(false), 1400);
        })
      }
    >
      {copied() ? <Check size={14} /> : <Copy size={14} />}
    </button>
  );
}
function inline(text: string) {
  return text
    .split(
      /(\x60[^\x60\n]+\x60|\*\*[^*\n]+\*\*|__[^_\n]+__|\*[^*\n]+\*|~~[^~\n]+~~|\[[^\]\n]+\]\(https?:\/\/[^\s)]+\))/g,
    )
    .map((part, index) => {
      if (!(index % 2)) return part;
      if (part.startsWith("\x60")) return <code>{part.slice(1, -1)}</code>;
      if (part.startsWith("~~")) return <del>{part.slice(2, -2)}</del>;
      if (part.startsWith("**") || part.startsWith("__")) return <strong>{part.slice(2, -2)}</strong>;
      if (part.startsWith("[")) {
        const pos = part.indexOf("](");
        return (
          <span title={part.slice(pos + 2, -1)} class="link">
            {part.slice(1, pos)} <CopyText label="Copy link" text={part.slice(pos + 2, -1)} />
          </span>
        );
      }
      return <em>{part.slice(1, -1)}</em>;
    });
}
function highlight(code: string) {
  return code
    .split(
      /(\/\/[^\n]*|#[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\b(?:fn|let|const|var|function|return|import|from|pub|struct|impl|mod|use|type|interface|async|await|def|class|for|if|else|match|while|in|true|false|null|None|Some|export|new|select|where|SELECT|FROM|WHERE)\b|\b\d+(?:\.\d+)?\b)/g,
    )
    .map((chunk, i) =>
      i % 2 ? (
        <span
          class={
            /^(#|\/\/)/.test(chunk)
              ? "comment"
              : /^["']/.test(chunk)
                ? "literal"
                : /^\d/.test(chunk)
                  ? "number"
                  : "keyword"
          }
        >
          {chunk}
        </span>
      ) : (
        chunk
      ),
    );
}
const cells = (line: string) =>
  line
    .trim()
    .replace(/^\||\|$/g, "")
    .split("|")
    .map((v) => v.trim());
function blocks(text: string) {
  const lines = text.split(/\r?\n/),
    result = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i++]!;
    if (!line.trim()) continue;
    const fence = line.match(/^\s*(\x60{3,}|~{3,})(.*)/);
    if (fence) {
      const code = [];
      while (i < lines.length && !lines[i]!.trim().startsWith(fence[1]!)) code.push(lines[i++]);
      i++;
      const source = code.join("\n");
      result.push(
        <div>
          <div class="between muted">
            {fence[2]}
            <CopyText text={source} label="Copy code" />
          </div>
          <pre>
            <code>{highlight(source)}</code>
          </pre>
        </div>,
      );
    } else if (line.includes("|") && /^\s*\|?\s*:?-{3,}:?\s*\|/.test(lines[i] ?? "")) {
      i++;
      const rows: string[][] = [];
      while (lines[i]?.includes("|")) rows.push(cells(lines[i++]!));
      const table = tableOrder("");
      const labels = cells(line);
      const columns: Columns<string[]> = {};
      labels.forEach((_, index) => {
        columns[index] = (row) => {
          const value = row[index];
          if (!value) return null;
          return /^-?\d+(,\d{3})*(\.\d+)?%?$/.test(value) ? Number(value.replace(/[,%]/g, "")) : value;
        };
      });
      result.push(
        <div class="tableWrap">
          <table>
            <table.Headers names={Object.keys(columns)} labels={labels} text={Object.keys(columns)} />
            <tbody>
              <For each={table.sort(rows, columns)}>{(r) => (
                <tr>
                  {r.map((cell) => (
                    <td>{inline(cell)}</td>
                  ))}
                </tr>
              )}</For>
            </tbody>
          </table>
        </div>,
      );
    } else if (/^#{1,6}\s/.test(line)) {
      const label = inline(line.replace(/^#+\s+/, ""));
      result.push(
        line.startsWith("###") ? (
          <h4>{label}</h4>
        ) : line.startsWith("##") ? (
          <h3>{label}</h3>
        ) : (
          <h2>{label}</h2>
        ),
      );
    } else if (/^\s*(?:[-+*]|\d+\.)\s/.test(line)) {
      const numbered = /^\s*\d+\./.test(line);
      const re = numbered ? /^\s*\d+\.\s+/ : /^\s*[-+*]\s+/;
      const items = [line];
      while (i < lines.length && re.test(lines[i]!)) items.push(lines[i++]!);
      const children = items.map((item) => <li>{inline(item.replace(re, ""))}</li>);
      result.push(numbered ? <ol>{children}</ol> : <ul>{children}</ul>);
    } else if (line.startsWith("> ")) result.push(<blockquote>{inline(line.slice(2))}</blockquote>);
    else if (/^[-*]{3,}$/.test(line)) result.push(<hr />);
    else result.push(<p>{inline(line)}</p>);
  }
  return result;
}
export function Markdown(props: { text: string; raw: boolean }) {
  return <div class="markdown">{props.raw ? <p>{props.text}</p> : blocks(props.text)}</div>;
}
