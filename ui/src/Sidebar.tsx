import { type KeyboardEvent, type ReactNode, useRef } from "react";
import { VIEWS, type ViewId } from "./views/views";

interface SidebarProps {
  current: ViewId;
  onSelect: (view: ViewId) => void;
  /** What stands at the bottom of the sidebar. */
  children?: ReactNode;
  /** A number to show on a view's entry, such as the exports that wait or run. Shown above 0. */
  badges?: Partial<Record<ViewId, number>>;
}

/**
 * The list of views. Tab reaches every entry; the arrow keys, Home and End move between them
 * as in a menu. `App` adds the Ctrl/Cmd+number shortcuts the entries announce.
 */
export function Sidebar({ current, onSelect, children, badges = {} }: SidebarProps) {
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);

  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    // With a modifier the keys belong to someone else, Cmd+↑ for example.
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const from = buttons.current.findIndex((button) => button === event.target);
    if (from < 0) return;
    const last = VIEWS.length - 1;
    let to: number;
    switch (event.key) {
      case "ArrowDown":
        to = from === last ? 0 : from + 1;
        break;
      case "ArrowUp":
        to = from === 0 ? last : from - 1;
        break;
      case "Home":
        to = 0;
        break;
      case "End":
        to = last;
        break;
      default:
        return;
    }
    // Moves focus only. Enter or Space then opens the view, as for any button.
    event.preventDefault();
    buttons.current[to]?.focus();
  }

  return (
    <nav className="sidebar" aria-label="Views" onKeyDown={onKeyDown}>
      {VIEWS.map(({ id, title }, index) => {
        const badge = badges[id] ?? 0;
        return (
          <button
            key={id}
            ref={(button) => {
              buttons.current[index] = button;
            }}
            type="button"
            className="nav-button"
            aria-label={badge > 0 ? `${title}, ${badge} unfinished` : undefined}
            aria-current={id === current ? "page" : undefined}
            aria-keyshortcuts={`Control+${index + 1} Meta+${index + 1}`}
            onClick={() => onSelect(id)}
          >
            {title}
            {badge > 0 && (
              <span className="nav-badge" aria-hidden="true">
                {badge}
              </span>
            )}
          </button>
        );
      })}
      <footer className="app-info">{children}</footer>
    </nav>
  );
}
