// @vitest-environment jsdom
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OsPermissionKind, OsPermissions } from "../../../bridge/types";
import { createTranslator } from "../../../i18n";
import { es } from "../../../i18n/es";
import { MACOS, renderWithShell, WINDOWS, type ShellSetup } from "../../../testing/shell";
import { PrivacyStep } from "../../onboarding/steps";
import { EngineSettingsProvider } from "./EngineSettings";
import { RECHECK_DELAY_MS } from "./OsPermissions";
import { PrivacySection } from "./PrivacySection";

const t = createTranslator("es");

function deferred<T>() {
  let resolve: (value: T) => void = () => undefined;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

/** Lets real time pass (the re-checks wait on purpose). */
function pause(ms: number): Promise<void> {
  return act(() => new Promise<void>((resolve) => setTimeout(resolve, ms)));
}

const NONE: OsPermissions = { screen_recording: false, accessibility: false, input_monitoring: false };

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

afterEach(() => {
  cleanup();
});

function renderPrivacy(setup: ShellSetup) {
  return renderWithShell(
    <EngineSettingsProvider>
      <PrivacySection />
    </EngineSettingsProvider>,
    { info: MACOS, ...setup },
  );
}

function block() {
  return screen.findByRole("region", { name: es["osperm.title"] });
}

function row(kind: OsPermissionKind): HTMLElement {
  const item = screen.getByText(es[`osperm.${kind}`]).closest("li");
  if (!item) throw new Error(`no row for ${kind}`);
  return item;
}

const requestButton = (kind: OsPermissionKind) => `${es["osperm.request"]}: ${es[`osperm.${kind}`]}`;
const openButton = (kind: OsPermissionKind) => `${es["osperm.open"]}: ${es[`osperm.${kind}`]}`;

describe("macOS permissions block", () => {
  it("stays hidden when the shell reports no macOS permissions", async () => {
    const { shell } = renderPrivacy({ info: WINDOWS, handlers: { os_permissions: () => null } });
    // The Aeris consent is there regardless.
    await screen.findByRole("switch", { name: es["privacy.screen"] });
    await waitFor(() => expect(shell.callsTo("os_permissions")).toHaveLength(1));
    await act(async () => undefined);
    expect(screen.queryByRole("region", { name: es["osperm.title"] })).toBeNull();
    expect(screen.queryByText(es["osperm.title"])).toBeNull();
  });

  it("shows each permission with its status, apart from the Aeris consent", async () => {
    renderPrivacy({
      handlers: { os_permissions: () => ({ screen_recording: true, accessibility: false, input_monitoring: false }) },
    });
    const region = await block();
    expect(within(region).getByText(es["osperm.intro"])).toBeTruthy();
    expect(within(region).queryByRole("switch")).toBeNull();
    expect(within(row("screen_recording")).getByText(es["osperm.granted"])).toBeTruthy();
    expect(within(row("accessibility")).getByText(es["osperm.missing"])).toBeTruthy();
    expect(within(row("input_monitoring")).getByText(es["osperm.missing"])).toBeTruthy();
    expect(within(row("input_monitoring")).getByText(es["osperm.input_monitoring.why"])).toBeTruthy();
    // Nothing to ask for once granted; the settings pane stays reachable.
    expect(screen.queryByRole("button", { name: requestButton("screen_recording") })).toBeNull();
    expect(screen.getByRole("button", { name: openButton("screen_recording") })).toBeTruthy();
  });

  it("asks for and opens exactly the permission of the row", async () => {
    const { shell } = renderPrivacy({
      handlers: {
        os_permissions: () => NONE,
        request_os_permission: (args) => ({ ...NONE, [String(args.kind)]: true }),
        open_os_privacy_settings: () => null,
      },
    });
    await block();
    fireEvent.click(screen.getByRole("button", { name: requestButton("accessibility") }));
    await waitFor(() => expect(within(row("accessibility")).getByText(es["osperm.granted"])).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: openButton("input_monitoring") }));
    await waitFor(() => expect(shell.callsTo("open_os_privacy_settings")).toHaveLength(1));
    expect(shell.callsTo("request_os_permission")).toEqual([{ kind: "accessibility" }]);
    expect(shell.callsTo("open_os_privacy_settings")).toEqual([{ kind: "input_monitoring" }]);
  });

  it("hints at restarting Aeris when Screen Recording is still off after asking", async () => {
    renderPrivacy({ handlers: { os_permissions: () => NONE, request_os_permission: () => NONE } });
    await block();
    // The notes appear in a live region that is there from the start, so they are announced.
    const status = within(row("screen_recording")).getByRole("status");
    expect(status.textContent).toBe("");
    expect(screen.queryByText(es["osperm.restart"])).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: requestButton("screen_recording") }));
    expect(await screen.findByText(es["osperm.restart"])).toBeTruthy();
    expect(within(status).getByText(es["osperm.notGranted"])).toBeTruthy();
    expect(within(status).getByText(es["osperm.restart"])).toBeTruthy();
    expect(within(row("accessibility")).queryByText(es["osperm.restart"])).toBeNull();
  });

  it("reads the status again when the window gets the focus back", async () => {
    let reads = 0;
    const { shell } = renderPrivacy({
      handlers: {
        os_permissions: () => {
          reads += 1;
          return reads === 1 ? NONE : { ...NONE, input_monitoring: true };
        },
      },
    });
    await block();
    expect(within(row("input_monitoring")).getByText(es["osperm.missing"])).toBeTruthy();
    act(() => {
      fireEvent.focus(window);
    });
    await waitFor(() => expect(within(row("input_monitoring")).getByText(es["osperm.granted"])).toBeTruthy(), {
      timeout: 2000,
    });
    expect(shell.callsTo("os_permissions")).toHaveLength(2);
  });

  it("reads once when focus and visibility come back together", async () => {
    const { shell } = renderPrivacy({ handlers: { os_permissions: () => NONE } });
    await block();
    act(() => {
      fireEvent.focus(window);
      document.dispatchEvent(new Event("visibilitychange"));
      fireEvent.focus(window);
    });
    expect(shell.callsTo("os_permissions")).toHaveLength(1);
    await waitFor(() => expect(shell.callsTo("os_permissions")).toHaveLength(2), { timeout: 2000 });
    await pause(RECHECK_DELAY_MS + 100);
    expect(shell.callsTo("os_permissions")).toHaveLength(2);
  });

  it("stops reading by itself after a failure, until checked again by hand", async () => {
    let reads = 0;
    const { shell } = renderPrivacy({
      handlers: {
        os_permissions: () => {
          reads += 1;
          return reads === 2 ? Promise.reject({ code: "timeout", message: "slow" }) : NONE;
        },
      },
    });
    const region = await block();
    act(() => {
      fireEvent.focus(window);
    });
    expect(await within(region).findByRole("alert", undefined, { timeout: 2000 })).toBeTruthy();
    act(() => {
      fireEvent.focus(window);
    });
    await pause(RECHECK_DELAY_MS + 100);
    expect(shell.callsTo("os_permissions")).toHaveLength(2);
    fireEvent.click(within(region).getByRole("button", { name: es["osperm.recheck"] }));
    await waitFor(() => expect(within(region).queryByRole("alert")).toBeNull());
    expect(shell.callsTo("os_permissions")).toHaveLength(3);
    // Working again: the window coming back reads again.
    act(() => {
      fireEvent.focus(window);
    });
    await waitFor(() => expect(shell.callsTo("os_permissions")).toHaveLength(4), { timeout: 2000 });
  });

  it("stops listening when it goes away, and ignores a late answer", async () => {
    const answer = deferred<unknown>();
    const { shell, unmount } = renderPrivacy({ handlers: { os_permissions: () => answer.promise } });
    await waitFor(() => expect(shell.callsTo("os_permissions")).toHaveLength(1));
    const errors = vi.spyOn(console, "error").mockImplementation(() => undefined);
    try {
      unmount();
      act(() => {
        fireEvent.focus(window);
        document.dispatchEvent(new Event("visibilitychange"));
      });
      await act(async () => {
        answer.resolve(NONE);
        await answer.promise;
      });
      await pause(RECHECK_DELAY_MS + 100);
      expect(shell.callsTo("os_permissions")).toHaveLength(1);
      expect(errors).not.toHaveBeenCalled();
    } finally {
      errors.mockRestore();
    }
  });

  it("shows failures inline and keeps the rest of the page", async () => {
    renderPrivacy({
      handlers: {
        os_permissions: () => NONE,
        request_os_permission: () => Promise.reject({ code: "internal", message: "prompt failed" }),
      },
    });
    await block();
    fireEvent.click(screen.getByRole("button", { name: requestButton("input_monitoring") }));
    const alert = await within(row("input_monitoring")).findByRole("alert");
    expect(alert.textContent).toBe(t("osperm.actionError", { message: t("error.internal", { message: "prompt failed" }) }));
    expect(screen.getByRole("switch", { name: es["privacy.mic"] })).toBeTruthy();
  });

  it("explains on macOS when the status cannot be read, and checks again on demand", async () => {
    let reads = 0;
    renderPrivacy({
      handlers: {
        os_permissions: () => {
          reads += 1;
          return reads === 1 ? Promise.reject({ code: "internal", message: "no answer" }) : NONE;
        },
      },
    });
    const region = await block();
    expect(within(region).getByRole("alert").textContent).toBe(
      t("osperm.loadError", { message: t("error.internal", { message: "no answer" }) }),
    );
    fireEvent.click(within(region).getByRole("button", { name: es["osperm.recheck"] }));
    await waitFor(() => expect(within(region).queryByRole("alert")).toBeNull());
    expect(row("screen_recording")).toBeTruthy();
  });

  it("is part of the privacy step of the first run", async () => {
    renderWithShell(<PrivacyStep />, { info: MACOS, handlers: { os_permissions: () => NONE } });
    const region = await block();
    expect(within(region).getByRole("heading", { level: 2, name: es["osperm.title"] })).toBeTruthy();
  });
});
