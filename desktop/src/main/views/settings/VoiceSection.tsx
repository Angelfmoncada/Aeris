import { useState } from "react";
import type { SettingsDoc, SettingsSection, SttProvider, TtsProvider } from "../../../bridge/types";
import { Button } from "../../../components/Button";
import { Checkbox, SelectField, SwitchField, TextField } from "../../../components/Form";
import { useI18n } from "../../../i18n";
import { AudioDeviceSettings } from "./AudioDevices";
import { EngineGate, SaveBar, useDraft, useEngineSettings, type Draft } from "./EngineSettings";
import { anyOutOfRange, DraftNumber, Group, LanguageSelect } from "./fields";
import { MAX_LENGTHS, RANGES } from "./model";

const SECTIONS: readonly SettingsSection[] = ["voice"];
export const STT_PROVIDERS: readonly SttProvider[] = ["off", "deepgram", "openai", "whisper_local", "whisper_server"];
export const TTS_PROVIDERS: readonly TtsProvider[] = ["native", "openai", "elevenlabs", "cartesia", "off"];

/** Continuous listening is only enabled after the person reads and accepts what it means. */
function ContinuousConsent({ draft }: { draft: Draft }) {
  const { t } = useI18n();
  const [acknowledged, setAcknowledged] = useState(false);
  const enabled = draft.draft.voice.continuous_consent;
  if (enabled) {
    return (
      <SwitchField
        label={t("voice.continuous_consent")}
        checked
        onChange={(value) => draft.set("voice", "continuous_consent", value)}
      />
    );
  }
  return (
    <div className="ae-consentbox">
      <p className="ae-consentbox__text">{t("voice.continuous_consent.body")}</p>
      <Checkbox label={t("voice.continuous_consent.ack")} checked={acknowledged} onChange={setAcknowledged} />
      <Button
        size="sm"
        variant="primary"
        disabled={!acknowledged}
        onClick={() => draft.set("voice", "continuous_consent", true)}
      >
        {t("voice.continuous_consent")}
      </Button>
    </div>
  );
}

function VoiceForm({ doc }: { doc: SettingsDoc }) {
  const { t } = useI18n();
  const { save } = useEngineSettings();
  const draft = useDraft(doc, SECTIONS);
  const voice = draft.draft.voice;
  const tooLong = (value: string, max: number) => (value.length > max ? t("settings.tooLong", { max }) : null);
  const invalid =
    anyOutOfRange([[voice.vad_hangover_ms, RANGES.voice.vad_hangover_ms]]) ||
    voice.stt_model.length > MAX_LENGTHS.stt_model ||
    voice.tts_voice.length > MAX_LENGTHS.tts_voice ||
    voice.tts_model.length > MAX_LENGTHS.tts_model ||
    voice.wake_word.length > MAX_LENGTHS.wake_word ||
    voice.local_whisper_model.length > MAX_LENGTHS.local_whisper_model;

  return (
    <>
      <Group title={t("voice.group.listen")}>
        <SelectField<SttProvider>
          label={t("voice.stt")}
          value={voice.stt}
          options={STT_PROVIDERS.map((value) => ({ value, label: t(`voice.stt.${value}`) }))}
          onChange={(value) => draft.set("voice", "stt", value)}
        />
        {voice.stt !== "off" ? (
          <>
            <TextField
              label={t("voice.stt_model")}
              hint={t("voice.stt_model.hint")}
              value={voice.stt_model}
              maxLength={MAX_LENGTHS.stt_model}
              error={tooLong(voice.stt_model, MAX_LENGTHS.stt_model)}
              onChange={(value) => draft.set("voice", "stt_model", value)}
            />
            <LanguageSelect
              label={t("voice.stt_language")}
              value={voice.stt_language}
              onChange={(value) => draft.set("voice", "stt_language", value)}
            />
          </>
        ) : null}
        {voice.stt === "whisper_server" ? (
          <TextField
            label={t("voice.whisper_server_url")}
            type="url"
            value={voice.whisper_server_url}
            maxLength={500}
            onChange={(value) => draft.set("voice", "whisper_server_url", value)}
          />
        ) : null}
        {voice.stt === "whisper_local" ? (
          <TextField
            label={t("voice.local_whisper_model")}
            hint={t("voice.local_whisper_model.hint")}
            value={voice.local_whisper_model}
            maxLength={MAX_LENGTHS.local_whisper_model}
            onChange={(value) => draft.set("voice", "local_whisper_model", value)}
          />
        ) : null}
        <DraftNumber
          draft={draft}
          section="voice"
          field="vad_hangover_ms"
          range={RANGES.voice.vad_hangover_ms}
          label={t("voice.vad_hangover_ms")}
        />
      </Group>
      <Group title={t("voice.group.speak")}>
        <SelectField<TtsProvider>
          label={t("voice.tts")}
          value={voice.tts}
          options={TTS_PROVIDERS.map((value) => ({ value, label: t(`voice.tts.${value}`) }))}
          onChange={(value) => draft.set("voice", "tts", value)}
        />
        {voice.tts !== "off" ? (
          <>
            <TextField
              label={t("voice.tts_voice")}
              hint={t("voice.tts_voice.hint")}
              value={voice.tts_voice}
              maxLength={MAX_LENGTHS.tts_voice}
              onChange={(value) => draft.set("voice", "tts_voice", value)}
            />
            <TextField
              label={t("voice.tts_model")}
              value={voice.tts_model}
              maxLength={MAX_LENGTHS.tts_model}
              onChange={(value) => draft.set("voice", "tts_model", value)}
            />
          </>
        ) : null}
        <SwitchField
          label={t("voice.speak_replies")}
          checked={voice.speak_replies}
          onChange={(value) => draft.set("voice", "speak_replies", value)}
        />
        <SwitchField
          label={t("voice.barge_in")}
          checked={voice.barge_in}
          onChange={(value) => draft.set("voice", "barge_in", value)}
        />
      </Group>
      <Group title={t("voice.group.continuous")}>
        <ContinuousConsent draft={draft} />
        <TextField
          label={t("voice.wake_word")}
          hint={t("voice.wake_word.hint")}
          value={voice.wake_word}
          maxLength={MAX_LENGTHS.wake_word}
          onChange={(value) => draft.set("voice", "wake_word", value)}
        />
      </Group>
      <SaveBar draft={draft} invalid={invalid} onSave={save} />
    </>
  );
}

/** Devices come from the host and work without the engine; the rest are engine settings. */
export function VoiceSection() {
  return (
    <>
      <AudioDeviceSettings />
      <EngineGate>{(doc) => <VoiceForm doc={doc} />}</EngineGate>
    </>
  );
}
