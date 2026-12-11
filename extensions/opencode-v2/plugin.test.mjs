import { test } from "node:test"
import assert from "node:assert/strict"
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import plugin from "./publisher.js"

const delay = () => new Promise((resolve) => setTimeout(resolve, 300))

async function fixture(t) {
  const directory = mkdtempSync(join(tmpdir(), "opencode-v2-plugin-"))
  const original = { XDG_STATE_HOME: process.env.XDG_STATE_HOME, TMUX_PANE: process.env.TMUX_PANE }
  process.env.XDG_STATE_HOME = directory
  process.env.TMUX_PANE = "%fixture"
  const handlers = new Map()
  const state = {
    route: { type: "session", sessionID: "ses_one" },
    active: {}, permissions: [], forms: [], failure: undefined, pending: undefined,
    sessions: {
      ses_one: { id: "ses_one", title: "One", location: { directory: "/one" } },
      ses_two: { id: "ses_two", title: "Two", location: { directory: "/two" } },
      ses_child: { id: "ses_child", parentID: "ses_one", location: { directory: "/one" } },
      ses_grandchild: { id: "ses_grandchild", parentID: "ses_child", location: { directory: "/one" } },
    },
    locations: [],
  }
  const context = {
    location: { directory: "/launch" },
    ui: { router: { current: () => state.route } },
    data: {
      location: { default: () => ({ directory: "/default" }) },
      session: { get: (id) => state.sessions[id] },
      on: (type, handler) => { handlers.set(type, handler); return () => handlers.delete(type) },
    },
    client: {
      session: {
        active: async (options) => {
          state.signal = options?.signal
          if (state.failure) throw state.failure
          if (state.pending) return state.pending()
          return state.active
        },
        get: async ({ sessionID }) => state.sessions[sessionID],
      },
      permission: { request: { list: async ({ location }) => {
        state.locations.push(location)
        return { location, data: state.permissions }
      } } },
      form: { list: async ({ location }) => ({ location, data: state.forms }) },
    },
  }
  const path = join(directory, "tmux-agent-plane", "opencode", `${process.pid}.json`)
  let dispose
  t.after(() => {
    dispose?.()
    for (const [key, value] of Object.entries(original)) {
      if (value === undefined) delete process.env[key]
      else process.env[key] = value
    }
    rmSync(directory, { recursive: true })
  })
  dispose = await plugin.setup(context)
  return {
    state, context, path, handlers, dispose,
    read: () => JSON.parse(readFileSync(path, "utf8")),
    event: (type, sessionID) => handlers.get(type)?.({ type, data: { sessionID } }),
  }
}

test("V2 setup publishes the native session and returns cleanup", async (t) => {
  const { read, path, dispose, handlers } = await fixture(t)
  assert.equal(read().version, 1)
  assert.equal(read().pid, process.pid)
  assert.equal(read().pane_id, "%fixture")
  assert.equal(read().session_id, "ses_one")
  assert.equal(read().state, "idle")
  assert.equal(read().title, "One")
  assert.equal(read().completed_turns, 0)
  dispose()
  assert.equal(existsSync(path), false)
  assert.equal(handlers.size, 0)
})

test("V2 snapshots track work but only foreground execution events count completions", async (t) => {
  const { state, read, event } = await fixture(t)
  state.active = { ses_one: { type: "running" } }
  await delay()
  assert.equal(read().state, "working")
  assert.equal(read().completed_turns, 0)
  state.active = {}
  await delay()
  assert.equal(read().state, "idle")
  assert.equal(read().completed_turns, 0)

  event("session.execution.started", "ses_one")
  event("session.execution.succeeded", "ses_one")
  event("session.execution.succeeded", "ses_one")
  assert.equal(read().completed_turns, 0)
  await delay()
  assert.equal(read().completed_turns, 1)
  event("session.execution.started", "ses_child")
  event("session.execution.succeeded", "ses_child")
  await delay()
  assert.equal(read().completed_turns, 1)

  for (const outcome of ["failed", "interrupted"]) {
    event("session.execution.started", "ses_one")
    event(`session.execution.${outcome}`, "ses_one")
  }
  await delay()
  assert.equal(read().completed_turns, 3)
})

test("V2 permissions and forms block the selected root and its direct children at the session location", async (t) => {
  const { state, read } = await fixture(t)
  state.active = { ses_one: { type: "running" } }
  state.permissions = [{ sessionID: "ses_child", action: "shell" }]
  await delay()
  assert.equal(read().state, "blocked")
  assert.equal(read().detail, "permission: shell")
  assert.deepEqual(state.locations.at(-1), { directory: "/one" })
  state.permissions = []
  state.forms = [{ sessionID: "ses_one", title: "Questions", metadata: { kind: "question" }, fields: [{ key: "q0", title: "Fixture", description: "Which fixture?", type: "string" }] }]
  await delay()
  assert.equal(read().state, "blocked")
  assert.equal(read().detail, "question: Which fixture?")
  state.forms[0].sessionID = "ses_child"
  await delay()
  assert.equal(read().state, "blocked")
  state.forms[0].sessionID = "ses_grandchild"
  await delay()
  assert.equal(read().state, "working")
  state.forms[0].sessionID = "ses_two"
  await delay()
  assert.equal(read().state, "working")
  state.route = { type: "session", sessionID: "ses_child" }
  state.forms[0].sessionID = "ses_grandchild"
  await delay()
  assert.equal(read().state, "idle")
})

test("V2 navigation keeps one completion epoch and never adopts background work", async (t) => {
  const { state, read, event } = await fixture(t)
  const epoch = read().completion_epoch
  event("session.execution.started", "ses_one")
  state.route = { type: "home" }
  state.active = { ses_two: { type: "running" } }
  event("session.execution.succeeded", "ses_one")
  await delay()
  const home = read()
  assert.equal(home.state, "idle")
  assert.match(home.session_id, /:home$/)
  assert.equal(home.completed_turns, 1)
  assert.equal(home.completion_epoch, epoch)
  state.route = { type: "plugin", id: "example", name: "dashboard" }
  await delay()
  assert.equal(read().session_id, home.session_id)
  assert.equal(read().state, "idle")
  state.route = { type: "session", sessionID: "ses_two" }
  await delay()
  assert.equal(read().session_id, "ses_two")
  assert.equal(read().state, "working")
  assert.deepEqual(state.locations.at(-1), { directory: "/two" })
  state.route = { type: "session", sessionID: "ses_one" }
  await delay()
  assert.equal(read().session_id, "ses_one")
  assert.equal(read().completed_turns, 1)
  assert.equal(read().completion_epoch, epoch)
})

test("V2 invalid native snapshots and disconnections fail loudly and recover", async (t) => {
  const { state, read } = await fixture(t)
  for (const active of [null, [], { ses_one: { type: "sleeping" } }]) {
    state.active = active
    await delay()
    assert.equal(read().state, "error")
    assert.match(read().detail, /invalid native OpenCode/)
  }
  state.active = {}
  state.permissions = [{ sessionID: "ses_one", permission: "bash" }]
  await delay()
  assert.equal(read().state, "error")
  state.permissions = []
  state.forms = [{ sessionID: "ses_one", title: "Choose?" }]
  await delay()
  assert.equal(read().state, "error")
  state.forms = []
  state.failure = new Error("disconnected")
  await delay()
  assert.equal(read().state, "error")
  assert.match(read().detail, /disconnected/)
  assert.match(read().session_id, /:error$/)
  assert.equal(read().title, "OpenCode")
  state.failure = undefined
  await delay()
  assert.equal(read().state, "idle")
  state.route = { type: "unexpected" }
  await delay()
  assert.equal(read().state, "error")
  assert.match(read().detail, /unknown OpenCode route/)
})

test("V2 disposal cancels in-flight reads without recreating the status file", async (t) => {
  const { state, path, dispose } = await fixture(t)
  let finish
  let started
  const ready = new Promise((resolve) => { started = resolve })
  state.pending = () => new Promise((resolve) => { finish = resolve; started() })
  await ready
  const signal = state.signal
  dispose()
  assert.equal(signal?.aborted, true)
  finish({})
  await delay()
  assert.equal(existsSync(path), false)
})

test("V2 navigation and execution events invalidate in-flight snapshots atomically", async (t) => {
  const { state, read, event } = await fixture(t)
  const before = read()
  let finish
  let started
  const ready = new Promise((resolve) => { started = resolve })
  state.pending = () => new Promise((resolve) => { finish = resolve; started() })
  await ready
  event("session.execution.started", "ses_one")
  event("session.execution.succeeded", "ses_one")
  state.route = { type: "session", sessionID: "ses_two" }
  state.pending = undefined
  finish({ ses_one: { type: "running" } })
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(read(), before)
  await delay()
  assert.equal(read().session_id, "ses_two")
  assert.equal(read().state, "idle")
  assert.equal(read().completed_turns, 1)
})

test("V2 a form event invalidates an older unblocked snapshot", async (t) => {
  const { state, read, event } = await fixture(t)
  const before = read()
  let finish
  let started
  const ready = new Promise((resolve) => { started = resolve })
  state.pending = () => new Promise((resolve) => { finish = resolve; started() })
  await ready
  state.forms = [{ sessionID: "ses_one", title: "Choose?", fields: [{ key: "answer", type: "string" }] }]
  event("form.created", "ses_one")
  state.pending = undefined
  finish({})
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(read(), before)
  await delay()
  assert.equal(read().state, "blocked")
  assert.equal(read().detail, "question: Choose?")
})

test("V2 publishes a completion only together with fresh idle state", async (t) => {
  const { state, read, event } = await fixture(t)
  state.active = { ses_one: { type: "running" } }
  event("session.execution.started", "ses_one")
  await delay()
  const before = read()
  assert.equal(before.state, "working")
  assert.equal(before.completed_turns, 0)
  state.active = {}
  event("session.execution.succeeded", "ses_one")
  assert.deepEqual(read(), before)
  await delay()
  assert.equal(read().state, "idle")
  assert.equal(read().completed_turns, 1)
})

test("V2 ignores a failed request for a route the user has left", async (t) => {
  const { state, read } = await fixture(t)
  const before = read()
  let fail
  let started
  const ready = new Promise((resolve) => { started = resolve })
  state.pending = () => new Promise((_, reject) => { fail = reject; started() })
  await ready
  state.route = { type: "home" }
  state.pending = undefined
  fail(new Error("old route disconnected"))
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(read(), before)
  await delay()
  assert.equal(read().state, "idle")
  assert.match(read().session_id, /:home$/)
})

test("V2 publisher does nothing outside tmux", async () => {
  const original = process.env.TMUX_PANE
  delete process.env.TMUX_PANE
  try {
    assert.equal(await plugin.setup({}), undefined)
  } finally {
    if (original !== undefined) process.env.TMUX_PANE = original
  }
})
