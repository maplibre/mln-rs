// Streams: a callback's calls are an async iterator of its items.

import { log, type LogMessage, MapLibreError } from "../src/index.ts";
import { native } from "../src/runtime/native.ts";
import * as assert from "./assert.ts";
import { assertKind, test, throwsKind, turn, watch } from "./harness.ts";
import { corruptCache, openCache, PROVOKED, provokeLogs } from "./support.ts";

const QUIET = { platformSeverities: 0 };

/** The items that remain in `stream`, until it ends. */
async function rest<T>(stream: AsyncIterable<T>): Promise<T[]> {
  const items: T[] = [];
  for await (const item of stream) {
    items.push(item);
  }
  return items;
}

/** The severities of `messages`' database messages. */
function database(messages: readonly LogMessage[]): string[] {
  return messages
    .filter((message) => message.event === "database")
    .map((message) => message.severity);
}

test("calls arrive in order as items", async () => {
  const messages = log.messages(QUIET);
  await provokeLogs();
  log.clearCallback();
  const received = (await rest(messages)).filter(
    (message) => message.event === "parse-style",
  );
  assert.equal(received.length, PROVOKED.length);
  received.forEach((message, index) => {
    assert.equal(message.severity, "warning");
    assert.match(message.message, PROVOKED[index] ?? /^$/);
  });
});

test("an item holds its call's values", async () => {
  const messages = log.messages(QUIET);
  await openCache(corruptCache());
  log.clearCallback();
  const received = await rest(messages);
  assert.deepEqual(database(received), ["error", "warning"]);
  const first = received.find((message) => message.event === "database");
  assert.match(first?.message ?? "", /file is not a database/);
  // A database error's code is SQLite's: SQLITE_NOTADB.
  assert.equal(first?.code, 26n);
});

test("a waiting consumer wakes for the next item", async () => {
  const messages = log.messages(QUIET);
  const waiting = watch(messages.next());
  await turn();
  assert.equal(waiting.settled, false);
  await provokeLogs();
  const next = await waiting.promise;
  assert.equal(next.done, false);
  await messages.return();
});

test("replacing or clearing the callback ends the stream", async () => {
  const ends: [string, () => void][] = [
    ["replaced", () => log.messages(QUIET)],
    [
      "cleared",
      () => {
        log.clearCallback();
      },
    ],
  ];
  for (const [what, end] of ends) {
    const messages = log.messages(QUIET);
    const waiting = messages.next();
    end();
    assert.deepEqual(await waiting, { value: undefined, done: true }, what);
    assert.deepEqual(await rest(messages), [], what);
  }
});

test("a full stream drops its oldest items, or its newest", async () => {
  const items = ["first", "second", "third", "fourth"];
  const cases: ["drop-oldest" | "drop-newest", string[]][] = [
    ["drop-oldest", ["third", "fourth"]],
    ["drop-newest", ["first", "second"]],
  ];
  for (const [overflow, kept] of cases) {
    const stream = native.testingStream(2, overflow, items);
    assert.deepEqual(await rest(stream), kept, overflow);
    assert.equal(stream.dropped, 2, overflow);
  }
});

test("a full stream that can't drop items ends with an error", async () => {
  const stream = native.testingStream(2, "fail", [
    "first",
    "second",
    "third",
    "fourth",
  ]);
  assert.deepEqual(
    [(await stream.next()).value, (await stream.next()).value],
    ["first", "second"],
  );
  await assert.rejects(stream.next(), (error: unknown) => {
    assertKind(error, "stream-overflow");
    return true;
  });
  assert.deepEqual(await stream.next(), { value: undefined, done: true });
  assert.equal(stream.dropped, 1);
});

test("a failed registration ends the stream with its error", async () => {
  const cases: [string | undefined, string | undefined][] = [
    [undefined, undefined],
    ["no handler", "failed"],
  ];
  for (const [failure, kind] of cases) {
    const stream = native.testingRegistered(["first"], failure);
    assert.deepEqual(await stream.next(), { value: "first", done: false });
    if (kind === undefined) {
      assert.deepEqual(await stream.next(), { value: undefined, done: true });
    } else {
      await assert.rejects(stream.next(), (error: unknown) => {
        assert.ok(error instanceof MapLibreError);
        assert.equal(error.kind, kind);
        assert.match(error.message, /no handler/);
        return true;
      });
    }
    assert.deepEqual(await stream.next(), { value: undefined, done: true });
  }
});

test("ending a stream ends its wait and drops later items", async () => {
  const ends: [
    string,
    (messages: AsyncDisposable & AsyncIterator<LogMessage>) => Promise<unknown>,
  ][] = [
    ["return", async (messages) => messages.return?.()],
    ["dispose", async (messages) => messages[Symbol.asyncDispose]()],
  ];
  for (const [what, end] of ends) {
    const messages = log.messages(QUIET);
    const waiting = messages.next();
    await end(messages);
    assert.deepEqual(await waiting, { value: undefined, done: true }, what);
    await provokeLogs();
    assert.deepEqual(await rest(messages), [], what);
  }
});

test("breaking out of a loop ends the stream", async () => {
  const messages = log.messages(QUIET);
  await provokeLogs();
  for await (const message of messages) {
    assert.equal(typeof message.message, "string");
    break;
  }
  assert.deepEqual(await messages.next(), { value: undefined, done: true });
});

test("ending a replaced stream keeps its replacement", async () => {
  const first = log.messages(QUIET);
  const second = log.messages(QUIET);
  await first.return();
  await provokeLogs();
  assert.equal((await second.next()).done, false);
  await second.return();
});

test("one consumer waits at a time", async () => {
  const messages = log.messages(QUIET);
  const waiting = messages.next();
  await assert.rejects(messages.next(), (error: unknown) => {
    assertKind(error, "invalid-state");
    return true;
  });
  log.clearCallback();
  assert.deepEqual(await waiting, { value: undefined, done: true });
});

test("a registration's fields are checked before the callback is set", async () => {
  const cases: [unknown, string, RegExp][] = [
    [{ platformSeverities: "all" }, "type", /handler\.platformSeverities/],
    [{ platformSeverities: 1 << 9 }, "invalid-argument", /unknown bits/],
    [{}, "type", /handler\.platformSeverities/],
    [undefined, "type", /handler/],
  ];
  const kept = log.messages(QUIET);
  for (const [handler, kind, message] of cases) {
    const call = (): unknown => log.messages(handler as never);
    if (kind === "type") {
      assert.throws(call, (error: unknown) => {
        assert.ok(error instanceof TypeError);
        assert.match(error.message, message);
        return true;
      });
    } else {
      throwsKind(call, "invalid-argument");
    }
  }
  // None of them replaced the callback.
  await provokeLogs();
  assert.equal((await kept.next()).done, false);
  await kept.return();
});
