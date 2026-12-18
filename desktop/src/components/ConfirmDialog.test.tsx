// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RiskLevel } from "../bridge/types";
import { es } from "../i18n/es";
import type { PendingConfirm } from "../state/dialogs";
import { confirmParams } from "../testing/fixtures";
import { ARM_DELAY_MS, ConfirmDialog } from "./ConfirmDialog";

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.useFakeTimers();
  vi.setSystemTime(10_000);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function renderDialog(risk: RiskLevel, timeout_s = 30) {
  const onReply = vi.fn();
  const onDismiss = vi.fn();
  render(
    <ConfirmDialog
      pending={{ params: confirmParams({ confirm_id: "c1", risk, timeout_s }), receivedAt: Date.now() }}
      queued={0}
      onReply={onReply}
      onDismiss={onDismiss}
    />,
  );
  return {
    onReply,
    onDismiss,
    dialog: screen.getByRole("alertdialog"),
    deny: screen.getByRole("button", { name: es["confirm.deny"] }),
    approve: screen.getByRole("button", { name: es["confirm.approve"] }),
  };
}

function advance(ms: number) {
  act(() => {
    vi.advanceTimersByTime(ms);
  });
}

describe("ConfirmDialog", () => {
  it("opens with the focus on Deny", () => {
    const { deny, dialog } = renderDialog("high");
    expect(document.activeElement).toBe(deny);
    expect(dialog.getAttribute("aria-modal")).toBe("true");
  });

  it("never approves a high-risk action with Enter", () => {
    const { approve, onReply } = renderDialog("high");
    advance(ARM_DELAY_MS + 50);
    approve.focus();
    const notPrevented = fireEvent.keyDown(approve, { key: "Enter" });
    expect(notPrevented).toBe(false);
    expect(onReply).not.toHaveBeenCalled();
  });

  it("never approves with Enter, even when the engine reports a low risk", () => {
    const { approve, onReply } = renderDialog("low");
    advance(ARM_DELAY_MS + 50);
    approve.focus();
    expect(fireEvent.keyDown(approve, { key: "Enter" })).toBe(false);
    expect(onReply).not.toHaveBeenCalled();
  });

  it("ignores approval clicks until it is armed, then approves", async () => {
    const { approve, onReply } = renderDialog("critical");
    expect(approve).toHaveProperty("disabled", true);
    fireEvent.click(approve);
    expect(onReply).not.toHaveBeenCalled();
    advance(ARM_DELAY_MS + 50);
    expect(approve).toHaveProperty("disabled", false);
    await act(async () => {
      fireEvent.click(approve);
    });
    expect(onReply).toHaveBeenCalledWith("c1", true);
  });

  it("denies with Escape", async () => {
    const { dialog, onReply } = renderDialog("medium");
    await act(async () => {
      fireEvent.keyDown(dialog, { key: "Escape" });
    });
    expect(onReply).toHaveBeenCalledWith("c1", false);
  });

  it("only offers to close once the time is over", () => {
    const { onReply, onDismiss } = renderDialog("high", 1);
    advance(1_500);
    expect(screen.queryByRole("button", { name: es["confirm.approve"] })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: es["common.close"] }));
    expect(onDismiss).toHaveBeenCalledWith("c1");
    expect(onReply).not.toHaveBeenCalled();
  });
});

describe("ConfirmDialog after a reload", () => {
  const countdown = (seconds: number) => es["confirm.countdown"].replace("{seconds}", String(seconds));

  function renderRestored(pending: Partial<PendingConfirm>) {
    render(
      <ConfirmDialog
        pending={{ params: confirmParams({ confirm_id: "c1", timeout_s: 30 }), receivedAt: Date.now(), ...pending }}
        queued={0}
        onReply={vi.fn()}
        onDismiss={vi.fn()}
      />,
    );
  }

  it("counts down to the deadline the shell gave, not the full timeout", () => {
    renderRestored({ deadline: Date.now() + 5_000 });
    expect(screen.getByText(countdown(5))).toBeTruthy();
    expect(screen.queryByText(es["confirm.timeUncertain"])).toBeNull();
    advance(5_100);
    expect(screen.getByText(es["confirm.expired"])).toBeTruthy();
  });

  it("says the time left may be shorter when the shell did not give it", () => {
    renderRestored({ timeUncertain: true });
    expect(screen.getByText(countdown(30))).toBeTruthy();
    expect(screen.getByText(es["confirm.timeUncertain"])).toBeTruthy();
  });

  it("says nothing about the time of a live request", () => {
    renderRestored({});
    expect(screen.queryByText(es["confirm.timeUncertain"])).toBeNull();
  });
});
