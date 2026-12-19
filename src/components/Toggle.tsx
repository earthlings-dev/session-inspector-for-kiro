import * as s from "../styles/shell.css.ts";

interface Props {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
}

export function Toggle(props: Props) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={props.checked ? "true" : "false"}
      aria-label={props.label}
      onClick={() => props.onChange(!props.checked)}
      class={s.toggle({ checked: props.checked })}
    >
      <span class={s.thumb} />
    </button>
  );
}
