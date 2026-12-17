import { createTranslator, resolveLanguage, systemLanguage } from "../i18n";
import { Glyph } from "./Orb";

/**
 * Shown when the page is opened in a plain browser: the interface needs the Aeris Desktop shell
 * and does not pretend to work without it.
 */
export function OutsideTauri() {
  const t = createTranslator(resolveLanguage("auto", systemLanguage()));
  return (
    <main className="ae-outside">
      <Glyph size={56} />
      <h1 className="ae-outside__title">{t("outside.title")}</h1>
      <p className="ae-outside__body">{t("outside.body")}</p>
    </main>
  );
}
