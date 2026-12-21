// Host tests of the device suites' helpers. Run: node --test test/*.test.mts
import assert from "node:assert/strict";
import { test } from "node:test";
import { bringToFront, Fatal, tailnetState, type Hands, type LogReader } from "./device.mts";

const LOADED = "[1.0] loaded cache-ux0.bin";
const state = (flow: string, shared = false) => `[2.0] tailnet: state=running flow=${flow} shared=${shared} companion=true`;

test("the newest Tailnet line counts", () => {
  assert.deepEqual(tailnetState([LOADED]), {});
  const seen = tailnetState([state("none"), state("ask:share", true), LOADED, "[3.0] tailnet: job 1 Check"]);
  assert.deepEqual([seen.flow, seen.shared], ["ask:share", "true"]);
});

test("a screen that opens after the launch stops the run before any input", async () => {
  const pressed: string[] = [];
  const lines = [state("none")];
  const hands = { sent: 0, press: async (...b: string[]) => void pressed.push(...b) } as unknown as Hands;
  const log = { seen: 0, lines: async () => lines, nextState: async () => ({}) } as LogReader;
  setTimeout(() => lines.push(state("ask:share")), 20);
  await assert.rejects(bringToFront(hands, log, 0.1), (e: Error) => e instanceof Fatal && /ask:share/.test(e.message));
  assert.deepEqual(pressed, []);
});

test("with no screen open, ↑ goes out", async () => {
  const pressed: string[] = [];
  const hands = { sent: 0, press: async (...b: string[]) => void pressed.push(...b) } as unknown as Hands;
  const log = { seen: 0, lines: async () => [state("none")], nextState: async () => ({ inputs: "1", flow: "none" }) } as LogReader;
  await bringToFront(hands, log, 0);
  assert.deepEqual([pressed, hands.sent], [["up"], 1]);
});
