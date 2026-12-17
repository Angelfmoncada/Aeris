import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import { IconButton } from "../components/Button";
import { Glyph } from "../components/Orb";
import { useI18n } from "../i18n";
import { platformOf } from "../lib/platform";
import { useStore } from "../state/AppStore";

/**
 * Custom title bar. On macOS the system traffic lights sit over its left edge (overlay title bar
 * style), so it only leaves room for them; elsewhere it draws its own window controls.
 */
export function TitleBar() {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const platform = platformOf(state.desktop.info);
  const mac = platform === "macos";
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (mac) return undefined;
    const appWindow = getCurrentWindow();
    let disposed = false;
    let unlisten: (() => void) | null = null;
    const refresh = () => {
      appWindow.isMaximized().then(
        (value) => {
          if (!disposed) setMaximized(value);
        },
        () => undefined,
      );
    };
    refresh();
    appWindow.onResized(refresh).then(
      (fn) => {
        if (disposed) fn();
        else unlisten = fn;
      },
      () => undefined,
    );
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [mac]);

  const run = (action: () => Promise<void>) => {
    action().catch((error: unknown) => commands.reportError(error));
  };

  return (
    <header className={mac ? "ae-titlebar ae-titlebar--mac" : "ae-titlebar"} data-tauri-drag-region>
      <div className="ae-titlebar__brand" data-tauri-drag-region>
        <Glyph size={18} />
        <span className="ae-titlebar__name" data-tauri-drag-region>
          {t("app.name")}
        </span>
      </div>
      {mac ? null : (
        <div className="ae-titlebar__controls">
          <IconButton
            icon="minimize"
            size="sm"
            className="ae-winbtn"
            label={t("titlebar.minimize")}
            onClick={() => run(() => getCurrentWindow().minimize())}
          />
          <IconButton
            icon={maximized ? "restore" : "maximize"}
            size="sm"
            className="ae-winbtn"
            label={maximized ? t("titlebar.restore") : t("titlebar.maximize")}
            onClick={() => run(() => getCurrentWindow().toggleMaximize())}
          />
          <IconButton
            icon="close"
            size="sm"
            className="ae-winbtn ae-winbtn--close"
            label={t("titlebar.close")}
            title={t("titlebar.closeHint")}
            onClick={() => void commands.hideWindow("main")}
          />
        </div>
      )}
    </header>
  );
}
