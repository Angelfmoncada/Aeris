# ADR-0011: Audio del host con WASAPI y la misma forma en todas las plataformas

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

El host graba la voz de la persona y la envía al motor como frames `audio_in`. También
reproduce las respuestas habladas que el motor sintetiza y envía como frames `audio_out`.
Requisitos de la especificación y de las invariantes:

- El micrófono solo se abre con consentimiento y con un indicador visible (invariante 8).
  Además, los ajustes de privacidad del sistema se respetan y nunca se esquivan.
- Selección de dispositivos de entrada y de salida.
- Barge-in: la persona puede hablar encima de Aeris. La parada de emergencia, retirar el
  consentimiento y perder el enlace con el motor cortan el audio al momento.
- Rendimiento medible, sin dependencias innecesarias.

El documento del puente (`docs/ui-bridge.md`) preveía `cpal` para la captura.

## Decisión

1. **Contrato neutral en `aeris-platform`** (`audio.rs`). El trait `Desktop` tiene estos
   métodos con implementación por defecto `Unsupported`: `microphones()`,
   `open_microphone(device, rate, sink)`, `speakers()` y `open_speaker(device, rate)`.
   - El audio es siempre PCM mono `s16` a una tasa del protocolo (`MIC_RATES`, `SPEAKER_RATES`).
   - Un stream se cierra al soltarlo (`drop`), y el cierre espera a su hilo. Después nadie
     vuelve a llamar al sink.
   - `PlaybackQueue` reúne la lógica de reproducción común a todos los adaptadores: cola, lo
     que retiene el dispositivo, motivo de fin. Se prueba en cualquier sistema.
   - Si el adaptador no puede grabar o reproducir, el host no anuncia `audio.in` / `audio.out`.
     Así el motor no lo intenta y usa la voz nativa si existe.
2. **Windows: WASAPI en modo compartido, directamente con el crate `windows`.** Se usa con
   eventos y con `AUTOCONVERTPCM | SRC_DEFAULT_QUALITY`. Windows hace el remuestreo y la mezcla
   de canales, así que el host recibe y entrega siempre el formato del protocolo, sea cual sea
   el dispositivo.
   - Un hilo por stream: `aeris-mic` o `aeris-speaker`, con COM MTA y búfer de 200 ms.
   - `E_ACCESSDENIED` (privacidad de Windows), dispositivo en uso exclusivo, dispositivo
     invalidado y servicio de audio parado se explican en lenguaje claro y nunca se rodean.
3. **Política en el host, no en el adaptador.**
   - `voice.rs` comprueba el consentimiento antes y después de pedir el stream al motor. Enciende
     el indicador antes de abrir el dispositivo. Corta en frames de 20 ms con nivel en dBFS.
     Cierra el dispositivo antes de avisar al motor. Si el micrófono se pierde, emite
     `host.warning microphone_lost`.
   - `speaker.rs` reproduce un stream a la vez y una voz nueva corta a la anterior.
     `audio.stop`, la parada de emergencia, la desconexión y el apagado cortan al instante.
     Los frames tardíos de un stream cortado se descartan. Los frames y los cortes viajan por
     una sola cola, así un corte nunca adelanta a los frames enviados antes. Cada respuesta
     tiene un tope de 600 s, una cota de memoria sea cual sea el emisor.
4. **El motor siempre avisa de lo que el host puede seguir reproduciendo.** El streaming
   termina mucho antes que la reproducción. Por eso `stop_speaking()` envía `audio.stop` por
   la última voz entregada al host, aunque ya terminara de enviarse, y también por la voz
   nativa.

## Alternativas consideradas

- **`cpal`**: multiplataforma, pero añade una dependencia y una capa de conversión propia.
  Además oculta los códigos de error de WASAPI que la persona necesita para saber qué hacer,
  como la privacidad del micrófono. Con WASAPI directo el resampler y el mezclador son los del
  sistema. En macOS el adaptador usará Core Audio o AVAudioEngine con el mismo contrato.
- **Modo exclusivo de WASAPI**: menos latencia, pero bloquea el dispositivo a otras apps
  (llamadas, música). Se descarta.
- **Remuestrear en el host**: código propio que mantener y probar, cuando Windows ya lo hace
  con `AUTOCONVERTPCM`.
- **Contrapresión hacia el motor**: no hay control de flujo por stream en el WebSocket.
  Frenar la lectura retrasaría la parada de emergencia y las acciones. Se usa en su lugar una
  cola en memoria con tope por respuesta.

## Consecuencias

- Verificado en Windows 11 con dispositivos reales (`docs/PROGRESS.md` E-028, E-029):
  - micrófono a 16 kHz y 48 kHz;
  - altavoz a 24 kHz y 44,1 kHz;
  - el ritmo real coincide (1,00 s de audio suena en 1,01 s);
  - el corte con 5 s en cola tarda de 5 a 11 ms.
- La reproducción audible por una persona sigue pendiente (F7.8).
- No hay cancelación de eco. En escucha continua con altavoces, el micrófono puede oír a
  Aeris. El barge-in por VAD corta la voz en cuanto detecta habla, así que con auriculares o
  push-to-talk no hay problema. La cancelación de eco del sistema
  (`AudioCategory_Communications`) queda como mejora futura.
- macOS: el contrato y `PlaybackQueue` ya sirven. Falta implementar los dos adaptadores
  (bloqueo B1 para verificarlos).
