import { IconButton } from "../components/Button";
import { Icon, type IconName } from "../components/Icon";
import { Orb } from "../components/Orb";
import { useI18n } from "../i18n";
import { useStore } from "../state/AppStore";

export type View = "conversation" | "tasks" | "history" | "settings";

const ITEMS: readonly { view: View; icon: IconName }[] = [
  { view: "conversation", icon: "conversation" },
  { view: "tasks", icon: "tasks" },
  { view: "history", icon: "history" },
  { view: "settings", icon: "settings" },
];

interface SidebarProps {
  view: View;
  onNavigate: (view: View) => void;
}

export function Sidebar({ view, onNavigate }: SidebarProps) {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const agent = state.agent;
  const detail = agent.detail ?? (agent.phase ? t(`phase.${agent.phase}`) : null);

  return (
    <aside className="ae-sidebar">
      <nav className="ae-nav" aria-label={t("nav.label")}>
        <ul>
          {ITEMS.map((item) => (
            <li key={item.view}>
              <button
                type="button"
                className="ae-nav__item"
                aria-current={view === item.view ? "page" : undefined}
                onClick={() => onNavigate(item.view)}
              >
                <Icon name={item.icon} />
                <span>{t(`nav.${item.view}`)}</span>
              </button>
            </li>
          ))}
        </ul>
      </nav>
      <div className="ae-presence" aria-live="polite">
        <Orb state={agent.state} size="md" />
        <div className="ae-presence__text">
          <p className="ae-presence__state">{t(`agent.${agent.state}`)}</p>
          {detail ? <p className="ae-presence__detail">{detail}</p> : null}
        </div>
        <IconButton
          icon="float"
          size="sm"
          label={t("nav.assistant")}
          className="ae-presence__assistant"
          onClick={() => void commands.showWindow("assistant")}
        />
      </div>
    </aside>
  );
}
