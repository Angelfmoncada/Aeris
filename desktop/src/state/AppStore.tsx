import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
  type Dispatch,
  type ReactNode,
} from "react";
import { collectUnlisteners, type Bridge } from "../bridge/client";
import type { HostStatus } from "../bridge/types";
import {
  createTranslator,
  I18nProvider,
  resolveLanguage,
  systemLanguage,
  type Language,
  type Translate,
} from "../i18n";
import { useDocumentLanguage, useTheme } from "../lib/hooks";
import type { Action } from "./actions";
import { createCommands, initialUi, type AppCommands, type ConsentKind, type UiState } from "./commands";
import { restoreActions } from "./dialogs";
import { appReducer, engineConnected, initialState, notificationToAction, type AppState } from "./root";

export interface Store {
  bridge: Bridge;
  state: AppState;
  ui: UiState;
  commands: AppCommands;
  language: Language;
  /** The engine is linked and ready for `engine_call`. */
  connected: boolean;
}

const StoreContext = createContext<Store | null>(null);

interface ProviderProps {
  bridge: Bridge;
  children: ReactNode;
}

/** Wires the shell events to the reducers and exposes the commands to the window. */
export function AppStoreProvider({ bridge, children }: ProviderProps) {
  const [state, dispatch] = useReducer(appReducer, initialState);
  const [ui, setUi] = useState<UiState>(initialUi);
  const language = resolveLanguage(state.desktop.config?.language ?? "auto", systemLanguage());
  const t = useMemo<Translate>(() => createTranslator(language), [language]);

  const stateRef = useRef(state);
  const tRef = useRef(t);
  useLayoutEffect(() => {
    stateRef.current = state;
    tRef.current = t;
  });

  const commands = useMemo(
    () =>
      createCommands({
        bridge,
        dispatch,
        getState: () => stateRef.current,
        setUi,
        translator: () => tRef.current,
      }),
    [bridge],
  );

  useTheme(state.desktop.config?.theme ?? "system");
  useDocumentLanguage(language);
  useShellEvents(bridge, dispatch, commands);
  useHumanGates(bridge, dispatch, commands);

  const connected = engineConnected(state);
  useEffect(() => {
    if (connected) void commands.loadTasks();
  }, [connected, commands]);

  useMicWatch(ui.micStreamId, state.host?.mic_active === true, connected, commands);
  useConsentWatch(ui.consentPrompt, state.host, commands);

  const value = useMemo<Store>(
    () => ({ bridge, state, ui, commands, language, connected }),
    [bridge, state, ui, commands, language, connected],
  );
  return (
    <StoreContext.Provider value={value}>
      <I18nProvider language={language}>{children}</I18nProvider>
    </StoreContext.Provider>
  );
}

export function useStore(): Store {
  const store = useContext(StoreContext);
  if (!store) throw new Error("useStore must be used inside AppStoreProvider");
  return store;
}

function useShellEvents(bridge: Bridge, dispatch: Dispatch<Action>, commands: AppCommands) {
  useEffect(() => {
    let hostEventSeen = false;
    const dispose = collectUnlisteners(
      [
        bridge.onNotify((notification) => {
          const action = notificationToAction(notification, Date.now());
          if (action) dispatch(action);
          if (notification.method === "transcript" && notification.params.final) {
            commands.micStreamEnded(notification.params.stream_id);
          }
        }),
        bridge.onHostStatus((status) => {
          hostEventSeen = true;
          dispatch({ type: "host/status", status });
        }),
        bridge.onWarning((warning) => commands.warn(warning.code, warning.message)),
      ],
      (error) => commands.reportError(error),
    );

    bridge.hostStatus().then(
      (status) => {
        // A pushed status is newer than the answer to this request.
        if (!hostEventSeen) dispatch({ type: "host/status", status });
      },
      (error: unknown) => commands.reportError(error),
    );
    bridge.getDesktopConfig().then(
      (config) => dispatch({ type: "desktop/config", config }),
      (error: unknown) => commands.reportError(error),
    );
    bridge.appInfo().then(
      (info) => dispatch({ type: "desktop/info", info }),
      (error: unknown) => commands.reportError(error),
    );
    return dispose;
  }, [bridge, dispatch, commands]);
}

/**
 * Confirmations and Control requests: the live events, plus the ones the shell still holds when
 * this window starts (e.g. after a reload). Both go through the same actions, so a gate already
 * on screen is not shown twice, and one removed meanwhile (answered, closed or dropped with its
 * task) does not come back. Nothing here answers a gate: only a person does, in its dialog.
 */
function useHumanGates(bridge: Bridge, dispatch: Dispatch<Action>, commands: AppCommands) {
  useEffect(() => {
    let disposed = false;
    const subscriptions = [
      bridge.onConfirm((request) => dispatch({ type: "confirm/add", params: request.params, at: Date.now() })),
      bridge.onControl((request) =>
        dispatch({ type: "control/add", requestId: request.request_id, params: request.params, at: Date.now() }),
      ),
      bridge.onResolved((resolution) => dispatch({ type: "dialog/resolved", kind: resolution.kind, id: resolution.id })),
    ];
    const dispose = collectUnlisteners(subscriptions, (error) => commands.reportError(error));

    // Asked once the live events are wired, so no gate falls between the two.
    Promise.allSettled(subscriptions)
      .then(() => (disposed ? [] : bridge.pendingQuestions()))
      .then(
        (questions) => {
          if (disposed) return;
          for (const action of restoreActions(questions, Date.now())) dispatch(action);
        },
        (error: unknown) => {
          if (!disposed) commands.reportError(error);
        },
      );

    return () => {
      disposed = true;
      dispose();
    };
  }, [bridge, dispatch, commands]);
}

/** Hides a consent request once that permission is granted, from this window or another one. */
function useConsentWatch(prompt: ConsentKind | null, host: HostStatus | null, commands: AppCommands) {
  useEffect(() => {
    if (prompt === null || !host) return;
    const granted = prompt === "screen" ? host.consent.screen : host.consent.microphone;
    if (granted) commands.dismissConsentPrompt();
  }, [prompt, host, commands]);
}

/** Clears the local voice stream once the host releases the microphone or the engine goes away. */
function useMicWatch(streamId: string | null, micActive: boolean, connected: boolean, commands: AppCommands) {
  const seenActive = useRef(false);
  useEffect(() => {
    if (streamId === null) {
      seenActive.current = false;
      return;
    }
    if (!connected) {
      commands.micStreamEnded();
      return;
    }
    if (micActive) seenActive.current = true;
    else if (seenActive.current) commands.micStreamEnded();
  }, [streamId, micActive, connected, commands]);
}
