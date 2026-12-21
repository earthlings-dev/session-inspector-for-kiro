/** A single order for the headers and the complete set of rows, applied before display limits. */
import { createSignal, For } from "solid-js";
import { compareCells, type Cell } from "../lib/scope";

export type Columns<T> = Record<string, (row: T) => Cell>;
export function tableOrder(initial: string, ascending = false) {
  const [order, update] = createSignal({ key: initial, asc: ascending });
  function sort<T>(rows: T[], columns: Columns<T>) {
    const { key, asc } = order();
    const value = columns[key];
    if (!value) return rows;
    return rows.map((row) => ({ row, value: value(row) }))
      .sort((a, b) => compareCells(a.value, b.value, asc)).map(({ row }) => row);
  }
  function Headers(props: { names: string[]; text?: string[]; labels?: string[] }) {
    return (
      <thead>
        <tr>
          <For each={props.names}>
            {(key, i) => {
              const active = () => order().key === key;
              const direction = () => active() ? !order().asc : !!props.text?.includes(key);
              return (
                <th scope="col" aria-sort={active() ? order().asc ? "ascending" : "descending" : "none"}>
                  <button class="tableOrder" onClick={() => update({ key, asc: direction() })}
                    title={direction() ? "Sort ascending" : "Sort descending"}>
                    {props.labels?.[i()] ?? key}
                    <span aria-hidden="true">{active() ? order().asc ? "↑" : "↓" : "↕"}</span>
                  </button>
                </th>
              );
            }}
          </For>
        </tr>
      </thead>
    );
  }
  return { sort, Headers };
}
