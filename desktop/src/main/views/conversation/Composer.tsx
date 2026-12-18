import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import type { Mode } from "../../../bridge/types";
import { MicButton, ModePicker } from "../../../components/Controls";
import { Icon } from "../../../components/Icon";
import { useI18n } from "../../../i18n";
import { useStore } from "../../../state/AppStore";

interface ComposerProps {
  draft: string;
  onDraftChange: (text: string) => void;
}

/** Task input with the mode choice and the push-to-talk toggle. */
export function Composer({ draft, onDraftChange }: ComposerProps) {
  const { t } = useI18n();
  const { state, ui, commands, connected } = useStore();
  const ids = useId();
  const input = useRef<HTMLTextAreaElement>(null);
  const configMode = state.desktop.config?.default_mode;
  const [mode, setMode] = useState<Mode>(configMode ?? "background");
  const [modeTouched, setModeTouched] = useState(false);
  const [sending, setSending] = useState(false);
  const partial = state.conversation.partial;
  const listening = ui.micStreamId !== null || state.agent.state === "listening";

  useEffect(() => {
    if (!modeTouched && configMode) setMode(configMode);
  }, [configMode, modeTouched]);

  async function submit() {
    if (sending || draft.trim() === "") return;
    setSending(true);
    try {
      // The text stays when the request could not go out (missing consent, engine down).
      if ((await commands.startTask(draft, mode)) === "started") onDraftChange("");
    } finally {
      setSending(false);
      input.current?.focus();
    }
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      void submit();
    }
  }

  return (
    <form
      className="ae-composer"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      {listening ? (
        <p className="ae-composer__live" aria-live="polite">
          <Icon name="mic" size={14} />
          <span>{partial?.text ? partial.text : t("mic.listening")}</span>
        </p>
      ) : null}
      <div className="ae-composer__box">
        <label className="visually-hidden" htmlFor={`${ids}-input`}>
          {t("composer.label")}
        </label>
        <textarea
          id={`${ids}-input`}
          ref={input}
          className="ae-composer__input"
          rows={2}
          maxLength={4000}
          value={draft}
          placeholder={connected ? t("composer.placeholder") : t("composer.needsEngine")}
          aria-describedby={`${ids}-hint`}
          onChange={(event) => onDraftChange(event.target.value)}
          onKeyDown={onKeyDown}
        />
        <div className="ae-composer__actions">
          <MicButton />
          <button
            type="submit"
            className="ae-send"
            disabled={!connected || sending || draft.trim() === ""}
            aria-label={t("composer.send")}
            title={t("composer.send")}
          >
            <Icon name="send" size={18} />
          </button>
        </div>
      </div>
      <div className="ae-composer__footer">
        <ModePicker
          value={mode}
          onChange={(next) => {
            setMode(next);
            setModeTouched(true);
          }}
        />
        <p className="ae-composer__hint" id={`${ids}-hint`}>
          {t("composer.hint")}
        </p>
      </div>
    </form>
  );
}
