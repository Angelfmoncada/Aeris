// @vitest-environment jsdom
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EVENTS } from "../bridge/types";
import { createTranslator } from "../i18n";
import { es } from "../i18n/es";
import { confirmParams, task } from "../testing/fixtures";
import { renderWithShell, type FakeShell, type ShellSetup } from "../testing/shell";
import { GateDialogs } from "./GateDialogs";
import { NoticeStack } from "./NoticeStack";

const t = createTranslator("es");

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

afterEach(() => {
  cleanup();
});

const TITLE = "Enviar el correo";
const REASON = "Escribir en Notas";

/** Items of `pending_questions` as the shell sends them: the live event's payload plus `kind`. */
function confirmQuestion(id: string, title = TITLE) {
  return { kind: "confirm", params: confirmParams({ confirm_id: id, title }) };
}

function controlQuestion(id: string, taskId = "t1") {
  return { kind: "control", request_id: id, params: { task_id: taskId, reason: REASON } };
}

const countdown = (seconds: number) => es["confirm.countdown"].replace("{seconds}", String(seconds));

function deferred<T>() {
  let resolve: (value: T) => void = () => undefined;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

function button(name: string): HTMLButtonElement {
  const element = screen.getByRole("button", { name });
  if (!(element instanceof HTMLButtonElement)) throw new Error(`${name} is not a button`);
  return element;
}

const waiting = (count: number) => es["confirm.more"].replace("{count}", String(count));

describe("gates restored after a reload", () => {
  it("come back oldest first, disarmed, and wait for a person", async () => {
    const { shell } = renderWithShell(<GateDialogs />, {
      handlers: {
        pending_questions: () => [confirmQuestion("c1"), controlQuestion("q1")],
        confirm_reply: () => null,
        control_reply: () => null,
      },
    });
    expect(await screen.findByText(TITLE)).toBeTruthy();
    expect(screen.getByText(waiting(1))).toBeTruthy();
    expect(button(es["confirm.approve"]).disabled).toBe(true);
    await waitFor(() => expect(button(es["confirm.approve"]).disabled).toBe(false), { timeout: 2000 });
    expect(shell.callsTo("pending_questions")).toEqual([{}]);
    expect(shell.callsTo("confirm_reply")).toEqual([]);

    fireEvent.click(button(es["confirm.deny"]));
    expect(await screen.findByText(es["control.heading"])).toBeTruthy();
    expect(shell.callsTo("confirm_reply")).toEqual([{ confirm_id: "c1", approved: false }]);
    expect(screen.getByText(REASON)).toBeTruthy();
    expect(button(es["control.grant"]).disabled).toBe(true);
    expect(shell.callsTo("control_reply")).toEqual([]);
  });

  it("are shown once when a live event brings the same gate", async () => {
    const answer = deferred<unknown>();
    const { shell } = renderWithShell(<GateDialogs />, { handlers: { pending_questions: () => answer.promise } });
    await waitFor(() => expect(shell.callsTo("pending_questions")).toHaveLength(1));
    act(() => {
      shell.emit(EVENTS.confirm, { params: confirmParams({ confirm_id: "c1" }) });
    });
    expect(await screen.findByText(TITLE)).toBeTruthy();
    await act(async () => {
      answer.resolve([confirmQuestion("c1"), controlQuestion("q1")]);
      await answer.promise;
    });
    expect(await screen.findByText(waiting(1))).toBeTruthy();
    expect(screen.queryByText(waiting(2))).toBeNull();
    expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
  });

  it("leave out a gate resolved while the list was on its way", async () => {
    const answer = deferred<unknown>();
    const { shell } = renderWithShell(<GateDialogs />, { handlers: { pending_questions: () => answer.promise } });
    await waitFor(() => expect(shell.callsTo("pending_questions")).toHaveLength(1));
    act(() => {
      shell.emit(EVENTS.resolved, { kind: "confirm", id: "c1", outcome: "approved" });
    });
    await act(async () => {
      answer.resolve([confirmQuestion("c1", "Borrar la carpeta"), controlQuestion("q1")]);
      await answer.promise;
    });
    expect(await screen.findByText(es["control.heading"])).toBeTruthy();
    expect(screen.queryByText("Borrar la carpeta")).toBeNull();
  });

  it("skip malformed items and keep the valid ones", async () => {
    renderWithShell(<GateDialogs />, {
      handlers: {
        pending_questions: () => [
          null,
          { kind: "confirm", params: { ...confirmParams({ title: "Sin identificador" }), confirm_id: 7 } },
          { kind: "confirm", params: { ...confirmParams({ title: "Riesgo raro" }), risk: "extreme" } },
          { kind: "plan", params: confirmParams({ title: "Otro tipo" }) },
          controlQuestion("q1"),
        ],
      },
    });
    expect(await screen.findByText(es["control.heading"])).toBeTruthy();
    expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
    for (const title of ["Sin identificador", "Riesgo raro", "Otro tipo"]) expect(screen.queryByText(title)).toBeNull();
  });

  it("are asked for once even when React runs the effects twice", async () => {
    const { shell } = renderWithShell(<GateDialogs />, {
      strict: true,
      handlers: { pending_questions: () => [confirmQuestion("c1")] },
    });
    expect(await screen.findByText(TITLE)).toBeTruthy();
    expect(shell.callsTo("pending_questions")).toHaveLength(1);
    expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
    expect(screen.queryByText(waiting(1))).toBeNull();
  });

  it("count down from the time the shell says is left, or warn that it may be shorter", async () => {
    renderWithShell(<GateDialogs />, {
      handlers: {
        pending_questions: () => [{ ...confirmQuestion("c1"), remaining_ms: 7_000 }, confirmQuestion("c2", "Borrar la carpeta")],
        confirm_reply: () => null,
      },
    });
    expect(await screen.findByText(TITLE)).toBeTruthy();
    expect(screen.getByText(countdown(7))).toBeTruthy();
    expect(screen.queryByText(es["confirm.timeUncertain"])).toBeNull();
    fireEvent.click(button(es["confirm.deny"]));
    expect(await screen.findByText("Borrar la carpeta")).toBeTruthy();
    expect(screen.getByText(countdown(30))).toBeTruthy();
    expect(screen.getByText(es["confirm.timeUncertain"])).toBeTruthy();
  });

  it("ignore Enter and early clicks on a restored confirmation", async () => {
    const { shell } = renderWithShell(<GateDialogs />, {
      handlers: { pending_questions: () => [confirmQuestion("c1")], confirm_reply: () => null },
    });
    await screen.findByText(TITLE);
    const early = button(es["confirm.approve"]);
    expect(early.disabled).toBe(true);
    fireEvent.click(early);
    fireEvent.keyDown(early, { key: "Enter" });
    await act(async () => undefined);
    expect(shell.callsTo("confirm_reply")).toEqual([]);
    await waitFor(() => expect(button(es["confirm.approve"]).disabled).toBe(false), { timeout: 2000 });
    const armed = button(es["confirm.approve"]);
    armed.focus();
    expect(fireEvent.keyDown(armed, { key: "Enter" })).toBe(false);
    await act(async () => undefined);
    expect(shell.callsTo("confirm_reply")).toEqual([]);
    expect(screen.getByText(TITLE)).toBeTruthy();
  });

  it("include Control requests, granted only by a deliberate click once armed", async () => {
    const { shell } = renderWithShell(<GateDialogs />, {
      handlers: { pending_questions: () => [controlQuestion("q1")], control_reply: () => null },
    });
    expect(await screen.findByText(es["control.heading"])).toBeTruthy();
    expect(screen.getByText(REASON)).toBeTruthy();
    const early = button(es["control.grant"]);
    expect(early.disabled).toBe(true);
    fireEvent.click(early);
    await act(async () => undefined);
    expect(shell.callsTo("control_reply")).toEqual([]);
    await waitFor(() => expect(button(es["control.grant"]).disabled).toBe(false), { timeout: 2000 });
    expect(fireEvent.keyDown(button(es["control.grant"]), { key: "Enter" })).toBe(false);
    await act(async () => undefined);
    expect(shell.callsTo("control_reply")).toEqual([]);
    fireEvent.click(button(es["control.grant"]));
    await waitFor(() => expect(shell.callsTo("control_reply")).toEqual([{ request_id: "q1", granted: true }]));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  });

  it("are not shown in a window that closed while the list was on its way", async () => {
    const answer = deferred<unknown>();
    const { shell, unmount } = renderWithShell(<GateDialogs />, { handlers: { pending_questions: () => answer.promise } });
    await waitFor(() => expect(shell.callsTo("pending_questions")).toHaveLength(1));
    const errors = vi.spyOn(console, "error").mockImplementation(() => undefined);
    try {
      unmount();
      await act(async () => {
        answer.resolve([confirmQuestion("c1")]);
        await answer.promise;
      });
      expect(errors).not.toHaveBeenCalled();
    } finally {
      errors.mockRestore();
    }
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(shell.callsTo("pending_questions")).toHaveLength(1);
  });

  it("report a failed list and still show live gates", async () => {
    const { shell } = renderWithShell(
      <>
        <GateDialogs />
        <NoticeStack />
      </>,
      { handlers: { pending_questions: () => Promise.reject({ code: "internal", message: "no list" }) } },
    );
    expect(await screen.findByText(t("error.internal", { message: "no list" }))).toBeTruthy();
    act(() => {
      shell.emit(EVENTS.confirm, { params: confirmParams({ confirm_id: "c1" }) });
    });
    expect(await screen.findByText(TITLE)).toBeTruthy();
  });
});

describe("a gate removed while the list is on its way does not come back", () => {
  /** Shows live gate c1, removes it with `remove`, then answers the pending list. */
  async function race(remove: (shell: FakeShell) => Promise<void>, setup: ShellSetup = {}, timeoutS = 30) {
    const answer = deferred<unknown>();
    const { shell } = renderWithShell(
      <>
        <GateDialogs />
        <NoticeStack />
      </>,
      { ...setup, handlers: { pending_questions: () => answer.promise, ...setup.handlers } },
    );
    await waitFor(() => expect(shell.callsTo("pending_questions")).toHaveLength(1));
    act(() => {
      shell.emit(EVENTS.confirm, { params: confirmParams({ confirm_id: "c1", timeout_s: timeoutS }) });
    });
    expect(await screen.findByText(TITLE)).toBeTruthy();
    await remove(shell);
    await waitFor(() => expect(screen.queryByText(TITLE)).toBeNull());
    await act(async () => {
      // q1 belongs to another task: once it shows, the list has been applied.
      answer.resolve([confirmQuestion("c1"), controlQuestion("q1", "t2")]);
      await answer.promise;
    });
    expect(await screen.findByText(es["control.heading"])).toBeTruthy();
    expect(screen.queryByText(TITLE)).toBeNull();
    return shell;
  }

  it("when the person denies it here", async () => {
    const shell = await race(
      async () => {
        fireEvent.click(button(es["confirm.deny"]));
      },
      { handlers: { confirm_reply: () => null } },
    );
    expect(shell.callsTo("confirm_reply")).toEqual([{ confirm_id: "c1", approved: false }]);
  });

  it("when the shell says it is no longer pending", async () => {
    await race(
      async () => {
        fireEvent.click(button(es["confirm.deny"]));
        expect(await screen.findByText(es["confirm.notPending"])).toBeTruthy();
      },
      { handlers: { confirm_reply: () => Promise.reject({ code: "not_found", message: "no pending confirmation" }) } },
    );
  });

  it("when the person closes it after its time ran out", async () => {
    await race(
      async () => {
        const close = await screen.findByRole("button", { name: es["common.close"] }, { timeout: 3000 });
        fireEvent.click(close);
      },
      {},
      1,
    );
  });

  it("when its task ends", async () => {
    await race(async (shell) => {
      act(() => {
        shell.emit(EVENTS.notify, {
          method: "task.updated",
          params: task({ task_id: "t1", state: "cancelled", updated_ms: 2_000 }),
        });
      });
    });
  });
});
