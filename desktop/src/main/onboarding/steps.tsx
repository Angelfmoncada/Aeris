import { useEffect, useState } from "react";
import { MODES, type SttProvider } from "../../bridge/types";
import { Button } from "../../components/Button";
import { ChoiceList, SelectField, SwitchField, TextField } from "../../components/Form";
import { HotkeyEditor } from "../../components/HotkeyEditor";
import { Icon } from "../../components/Icon";
import { useI18n } from "../../i18n";
import { describeError } from "../../lib/errors";
import { platformOf } from "../../lib/platform";
import { useStore } from "../../state/AppStore";
import { useHotkeySaver } from "../views/settings/DesktopSections";
import { useEngineSettings } from "../views/settings/EngineSettings";
import { KeyForm, useSecretStatus } from "../views/settings/KeysSection";
import { isVendor, joinSpec, LOCAL_VENDORS, splitSpec, VENDOR_SECRET, VENDORS, type Vendor } from "../views/settings/model";
import { OsPermissionsBlock } from "../views/settings/OsPermissions";
import { ConsentToggles } from "../views/settings/PrivacySection";
import { STT_PROVIDERS } from "../views/settings/VoiceSection";

function NeedsEngine() {
  const { t } = useI18n();
  return (
    <p className="ae-inline-note">
      <Icon name="info" size={16} />
      <span>{t("onb.needsEngine")}</span>
    </p>
  );
}

export function PrivacyStep() {
  const { t } = useI18n();
  return (
    <>
      <ConsentToggles />
      <p className="ae-inline-note">
        <Icon name="eye" size={16} />
        <span>{t("onb.privacy.indicators")}</span>
      </p>
      <p className="ae-field__hint">{t("privacy.excluded.hint")}</p>
      <OsPermissionsBlock headingLevel={2} />
    </>
  );
}

export function ModelStep() {
  const { t } = useI18n();
  const { bridge, connected, commands } = useStore();
  const { doc, save } = useEngineSettings();
  const secrets = useSecretStatus();
  const initial = splitSpec(doc?.models.planner ?? "");
  const [vendor, setVendor] = useState<Vendor>(isVendor(initial.vendor) ? initial.vendor : "anthropic");
  const [model, setModel] = useState(initial.model);
  const [base, setBase] = useState(doc?.providers.compatible_base ?? "");
  const [models, setModels] = useState<string[]>([]);
  const [status, setStatus] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!doc) return;
    const spec = splitSpec(doc.models.planner);
    if (isVendor(spec.vendor)) setVendor(spec.vendor);
    setModel(spec.model);
    setBase(doc.providers.compatible_base);
  }, [doc]);

  if (!connected) return <NeedsEngine />;
  const secretName = VENDOR_SECRET[vendor];
  const stored = secretName ? secrets.items.some((item) => item.name === secretName && item.configured) : false;
  const local = LOCAL_VENDORS.includes(vendor);

  async function test() {
    setBusy(true);
    try {
      const result = await bridge.engineCall("models.list", { provider: vendor });
      const ids = Array.isArray(result?.models)
        ? result.models.flatMap((item) => (typeof item?.id === "string" ? [item.id] : [])).slice(0, 500)
        : [];
      setModels(ids);
      setStatus({ ok: true, text: t("onb.model.testOk", { count: ids.length }) });
    } catch (error: unknown) {
      setStatus({ ok: false, text: t("onb.model.testFail", { message: describeError(t, error) }) });
    } finally {
      setBusy(false);
    }
  }

  async function apply() {
    const spec = joinSpec(vendor, model);
    setBusy(true);
    const message = await save({
      models: { planner: spec, decision: spec },
      ...(vendor === "compatible" ? { providers: { compatible_base: base.trim() } } : {}),
    });
    setBusy(false);
    if (message === null) commands.notify("success", "onb.model.applied");
    else setStatus({ ok: false, text: message });
  }

  return (
    <div className="ae-onb__form">
      <SelectField<Vendor>
        label={t("models.provider")}
        value={vendor}
        options={VENDORS.map((name) => ({ value: name, label: t(`provider.${name}`) }))}
        onChange={(next) => {
          setVendor(next);
          setModels([]);
          setStatus(null);
        }}
      />
      {local ? (
        <p className="ae-field__hint">{t("onb.model.localHint", { provider: t(`provider.${vendor}`) })}</p>
      ) : null}
      {vendor === "compatible" ? (
        <TextField label={t("onb.model.compatibleBase")} type="url" value={base} maxLength={500} onChange={setBase} />
      ) : null}
      {secretName ? (
        <div className="ae-onb__key">
          {stored ? (
            <p className="ae-inline-note ae-inline-note--ok">
              <Icon name="check" size={16} />
              <span>{t("onb.model.keyStored", { provider: t(`provider.${vendor}`) })}</span>
            </p>
          ) : null}
          <KeyForm name={secretName} onChanged={secrets.update} compact />
          <p className="ae-field__hint">{t("onb.model.keyHint")}</p>
        </div>
      ) : null}
      <div className="ae-onb__model">
        <label className="ae-field__label" htmlFor="onb-model">
          {t("models.model")}
        </label>
        <div className="ae-spec__row">
          <input
            id="onb-model"
            className="ae-input"
            list="onb-models"
            value={model}
            maxLength={190}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => setModel(event.target.value)}
          />
          <datalist id="onb-models">
            {models.map((id) => (
              <option key={id} value={id} />
            ))}
          </datalist>
          <Button size="sm" variant="ghost" busy={busy} onClick={() => void test()}>
            {t("onb.model.test")}
          </Button>
        </div>
      </div>
      {status ? (
        <p className={status.ok ? "ae-inline-note ae-inline-note--ok" : "ae-field__error"} role="status">
          {status.text}
        </p>
      ) : null}
      <Button variant="primary" busy={busy} disabled={model.trim() === ""} onClick={() => void apply()}>
        {t("onb.model.apply")}
      </Button>
    </div>
  );
}

export function VoiceStep() {
  const { t } = useI18n();
  const { connected, commands } = useStore();
  const { doc, save } = useEngineSettings();
  const [stt, setStt] = useState<SttProvider>(doc?.voice.stt ?? "off");
  const [speak, setSpeak] = useState(doc?.voice.speak_replies ?? false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!doc) return;
    setStt(doc.voice.stt);
    setSpeak(doc.voice.speak_replies);
  }, [doc]);

  if (!connected) return <NeedsEngine />;

  async function apply() {
    setBusy(true);
    const message = await save({ voice: { stt, speak_replies: speak } });
    setBusy(false);
    setError(message);
    if (message === null) commands.notify("success", "settings.saved");
  }

  return (
    <div className="ae-onb__form">
      <SelectField<SttProvider>
        label={t("voice.stt")}
        value={stt}
        options={STT_PROVIDERS.map((value) => ({ value, label: t(`voice.stt.${value}`) }))}
        onChange={setStt}
      />
      <SwitchField label={t("voice.speak_replies")} checked={speak} onChange={setSpeak} />
      {error ? <p className="ae-field__error">{error}</p> : null}
      <Button busy={busy} onClick={() => void apply()}>
        {t("onb.voice.apply")}
      </Button>
    </div>
  );
}

export function HotkeysStep() {
  const { state } = useStore();
  const save = useHotkeySaver();
  const config = state.desktop.config;
  if (!config) return null;
  return (
    <HotkeyEditor
      hotkeys={config.hotkeys}
      failures={state.desktop.hotkeyFailures}
      platform={platformOf(state.desktop.info)}
      onSave={save}
    />
  );
}

export function ModesStep() {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const value = state.desktop.config?.default_mode ?? "background";
  return (
    <ChoiceList
      legend={t("mode.label")}
      name="onb-mode"
      value={value}
      onChange={(mode) => void commands.updateDesktopConfig({ default_mode: mode })}
      options={MODES.map((mode) => ({ value: mode, label: t(`mode.${mode}`), description: t(`mode.${mode}.desc`) }))}
    />
  );
}
