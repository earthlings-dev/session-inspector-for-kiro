import { LayoutDashboard, List, Boxes, Sparkles, Settings, Search } from "@lucide/solid";
import * as s from "../styles/shell.css.ts";
import type { View } from "../App";

interface Props {
  view: View;
  onViewChange: (view: View) => void;
}

const TABS: { view: View; label: string; icon: typeof LayoutDashboard }[] = [
  { view: "dashboard", label: "Overview", icon: LayoutDashboard },
  { view: "search", label: "Search", icon: Search },
  { view: "analyze", label: "Analyze", icon: Sparkles },
  { view: "workspace", label: "Workspace", icon: Boxes },
  { view: "session", label: "Session", icon: List },
  { view: "settings", label: "Settings", icon: Settings },
];

/** Primary view navigation, shown as a top bar in the main panel. */
export function Tabs(props: Props) {
  return (
    <nav aria-label="Views" class={s.tabs}>
      {TABS.map(({ view, label, icon: Icon }) => (
        <button
          class={s.tab({ active: props.view === view })}
          aria-current={props.view === view ? "page" : undefined}
          onClick={() => props.onViewChange(view)}
        >
          <Icon size={14} /> {label}
        </button>
      ))}
    </nav>
  );
}
