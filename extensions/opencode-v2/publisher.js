import { mkdirSync, renameSync, writeFileSync, unlinkSync } from "node:fs"
import { homedir } from "node:os"
import { join } from "node:path"
import { randomUUID } from "node:crypto"

// Dependency-free publisher definition; tui.js supplies the official SDK wrapper.
export default {
  id: "tmux-agent-plane",
  async setup(context) {
    const pane = process.env.TMUX_PANE
    if (!pane) return
    const base = process.env.XDG_STATE_HOME || join(homedir(), ".local", "state")
    const directory = join(base, "tmux-agent-plane", "opencode")
    mkdirSync(directory, { recursive: true, mode: 0o700 })
    const path = join(directory, `${process.pid}.json`)
    const generation = randomUUID()
    const active = new Set()
    let completed = 0
    let disposed = false
    let polling = false
    let revision = 0
    let controller

    function write(value) {
      if (disposed) return
      const data = { version: 1, pid: process.pid, pane_id: pane, updated_at: Date.now(), completion_epoch: generation, completed_turns: completed, ...value }
      writeFileSync(`${path}.tmp`, JSON.stringify(data), { mode: 0o600 })
      renameSync(`${path}.tmp`, path)
    }

    // Only the ordered execution stream counts finished foreground turns.
    // Snapshots can overtake queued events and must never count completions.
    const stops = ["started", "succeeded", "failed", "interrupted"].map((outcome) =>
      context.data.on(`session.execution.${outcome}`, (event) => {
        revision++
        const id = event.data.sessionID
        if (outcome !== "started") {
          if (active.delete(id)) completed++
          return
        }
        const route = context.ui.router.current()
        if (route.type === "session" && route.sessionID === id) active.add(id)
      }),
    )
    for (const type of ["permission.asked", "permission.replied", "form.created", "form.replied", "form.cancelled", "session.renamed", "session.moved", "server.connected"]) {
      stops.push(context.data.on(type, () => { revision++ }))
    }

    function routeKey() {
      const route = context.ui.router.current()
      const location = route.type === "session" ? context.data.session.get(route.sessionID)?.location : undefined
      return JSON.stringify([route.type, route.sessionID, route.id, route.name, location, context.location ?? context.data.location.default()])
    }

    async function poll() {
      if (disposed || polling) return
      polling = true
      controller = new AbortController()
      const options = { signal: controller.signal }
      const deadline = setTimeout(() => controller.abort(new Error("OpenCode snapshot timed out")), 2_000)
      const before = revision
      const route = context.ui.router.current()
      const identity = routeKey()
      try {
        if (!["home", "session", "plugin"].includes(route.type)) throw new Error(`unknown OpenCode route ${route.type}`)
        const id = route.type === "session" ? route.sessionID : undefined
        if (route.type === "session" && (typeof id !== "string" || !id)) throw new Error("missing active session ID")
        const session = id ? await context.client.session.get({ sessionID: id }, options) : undefined
        if (id && (!session || session.id !== id || typeof session.location?.directory !== "string")) {
          throw new Error("invalid native OpenCode session")
        }
        const location = session?.location ?? context.location ?? context.data.location.default()
        const [executions, permissions, forms] = await Promise.all([
          context.client.session.active(options),
          context.client.permission.request.list({ location }, options),
          context.client.form.list({ location }, options),
        ])
        if (!executions || typeof executions !== "object" || Array.isArray(executions)
            || Object.values(executions).some((item) => item?.type !== "running")
            || !Array.isArray(permissions?.data) || !Array.isArray(forms?.data)
            || permissions.data.some((item) => typeof item?.sessionID !== "string" || typeof item.action !== "string")
            || forms.data.some((item) => typeof item?.sessionID !== "string" || typeof item.title !== "string" || !Array.isArray(item.fields))) {
          throw new Error("invalid native OpenCode snapshot")
        }
        const family = new Set(id ? [id] : [])
        if (session && !session.parentID) {
          const ids = new Set([...permissions.data, ...forms.data].map((item) => item.sessionID))
          ids.delete(session.id)
          ids.delete("global")
          await Promise.all([...ids].map(async (id) => {
            const child = await context.client.session.get({ sessionID: id }, options)
            if (!child || child.id !== id) throw new Error("invalid native OpenCode child session")
            if (child.parentID === session.id) family.add(id)
          }))
        }
        const permission = permissions.data.find((item) => family.has(item.sessionID))
        const form = forms.data.find((item) => family.has(item.sessionID) || item.sessionID === "global")
        const question = form?.metadata?.kind === "question" ? form.fields[0]?.description ?? form.title : form?.title
        if (before !== revision || identity !== routeKey()) return
        // Pair the event counter with fresh state in one atomic publication.
        // Absence from a successful native active-execution map means idle.
        write({
          session_id: id ?? `${generation}:home`,
          state: permission || form ? "blocked" : id && executions[id] ? "working" : "idle",
          detail: permission ? `permission: ${permission.action}` : form ? `question: ${question}` : null,
          title: session?.title ?? "OpenCode",
        })
      } catch (error) {
        if (before === revision && identity === routeKey()) {
          write({ session_id: `${generation}:error`, title: "OpenCode", state: "error", detail: String(error) })
        }
      } finally {
        clearTimeout(deadline)
        controller.abort()
        polling = false
      }
    }
    const timer = setInterval(() => { void poll() }, 250)
    await poll()
    return () => {
      disposed = true
      clearInterval(timer)
      controller?.abort()
      stops.forEach((stop) => stop())
      try { unlinkSync(path) } catch (error) { if (error.code !== "ENOENT") throw error }
    }
  },
}
