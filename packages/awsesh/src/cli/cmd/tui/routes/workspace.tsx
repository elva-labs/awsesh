import { createWorkflow, type WorkspaceBinding } from "@awsesh/core"
import { useTerminalDimensions } from "@opentui/solid"
import { batch, createMemo, createSignal, onMount, Show } from "solid-js"
import { useAccessSetEditor } from "../component/access-set-editor"
import { useAWS } from "../context/aws"
import { useAwsesh } from "../context/awsesh"
import { useCommand } from "../context/command"
import { useCredentials } from "../context/credentials"
import { useKeybind } from "../context/keybind"
import { useRoute } from "../context/route"
import { useTheme } from "../context/theme"
import { useDialog } from "../ui/dialog"
import { DialogAlert } from "../ui/dialog-alert"
import { DialogConfirm } from "../ui/dialog-confirm"
import { FilterableList } from "../ui/filterable-list"
import { Footer, Header, KeybindHint, Layout } from "../ui/layout"
import { useToast } from "../ui/toast"

export function WorkspaceScreen() {
  const awsesh = useAwsesh()
  const { workspaces, profileGroups } = awsesh
  const workflow = createWorkflow(awsesh)
  const aws = useAWS()
  const command = useCommand()
  const credentials = useCredentials()
  const keybind = useKeybind()
  const route = useRoute()
  const { theme } = useTheme()
  const dialog = useDialog()
  const editor = useAccessSetEditor()
  const toast = useToast()
  const dimensions = useTerminalDimensions()
  const folder = process.cwd()

  type Description = NonNullable<Awaited<ReturnType<typeof workspaces.describe>>>
  type WorkspaceProfile = Description["profiles"][number]

  const [description, setDescription] = createSignal<Description>()
  const [binding, setBinding] = createSignal<WorkspaceBinding>()
  const [busy, setBusy] = createSignal(false)
  const [status, setStatus] = createSignal("Looking for a workspace binding…")
  const [lookupError, setLookupError] = createSignal("")
  const [actionError, setActionError] = createSignal("")

  const organizations = createMemo(() => {
    const current = description()
    return current?.kind === "shared"
      ? [...new Set(current.profiles.map(({ org }) => org))].sort()
      : []
  })
  const trustStatus = () => {
    switch (binding()?.trust) {
      case "trusted": return "Trusted"
      case "changed": return "Targets changed · Review and trust again"
      case "untrusted": return "Not trusted · Review targets before trusting"
      default: return "Targets could not be resolved"
    }
  }

  async function run(action: () => Promise<void>) {
    if (busy()) return
    setBusy(true)
    setActionError("")
    try {
      await action()
    } catch (error) {
      setActionError(error instanceof Error ? error.message : String(error))
    } finally {
      setStatus("")
      setBusy(false)
    }
  }

  async function load() {
    setStatus("Looking for a workspace binding…")
    let current: Description | undefined
    let reviewed: WorkspaceBinding | undefined
    let issue = ""
    try {
      current = await workspaces.describe(folder)
      if (current) {
        const inspected = await workspaces.inspect(folder)
        if (inspected?.root !== current.root || inspected.source.kind !== current.kind
          || (inspected.source.kind === "personal" && inspected.source.group !== current.name)) {
          throw new Error("The workspace binding changed while loading. Refresh to review it again.")
        }
        reviewed = inspected
      }
    } catch (error) {
      issue = error instanceof Error ? error.message : String(error)
    }
    batch(() => {
      setDescription(current)
      setBinding(reviewed)
      setLookupError(issue)
    })
  }

  onMount(() => void run(load))

  async function attach(current?: Description) {
    const root = current?.root ?? folder
    const kind = await editor.select<Description["kind"]>("Choose workspace binding type", [
      { title: "Personal", value: "personal", description: "Keep the binding in your local awsesh configuration" },
      { title: "Shared", value: "shared", description: "Write .sesh/workspace.json to share with your team" },
    ], current?.kind)
    if (!kind) return

    const sets = await profileGroups.list()
    const selected = await editor.select<string | null>(
      "Choose an access set for this workspace",
      [
        ...sets.map(({ name, profiles }) => ({
          title: name,
          value: name,
          description: profiles.map(({ alias }) => alias).join(" · "),
          category: "Saved access sets",
        })),
        { title: "Create access set", value: null, category: "Actions" },
      ],
      current?.name,
      "Search access sets",
    )
    if (selected === undefined) return
    const name = selected ?? (await editor.createSet(setStatus))?.name
    if (!name) return

    setStatus("Saving workspace binding…")
    if (kind === "personal") await workspaces.bind(root, name)
    else await workspaces.share(root, name)
    await load()
    const effective = description()
    if (effective && (effective.root !== root || effective.kind !== kind)) {
      throw new Error(`Binding saved at ${root}. The ${effective.kind} binding at ${effective.root} still takes precedence.`)
    }
    toast.show({ variant: "success", message: "Workspace binding saved" })
  }

  async function mapOrganization() {
    const org = await editor.select("Map shared organization", organizations().map((org) => ({ title: org, value: org })))
    if (!org) return
    const sessions = await awsesh.sessions.list()
    if (!sessions.length) throw new Error("Add an SSO session on the Sessions screen first.")
    const sessionName = await editor.select(
      `Choose local SSO session for ${org}`,
      sessions.map(({ name, startUrl }) => ({ title: name, description: startUrl, value: name })),
      binding()?.targets.find((target) => target.org === org)?.sessionName,
      "Search sessions",
    )
    if (!sessionName) return
    await workspaces.mapOrganization(org, sessionName)
    await load()
    toast.show({ variant: "success", message: `Mapped ${org} to ${sessionName}` })
  }

  async function trustWorkspace(reviewed: WorkspaceBinding) {
    if (!await DialogConfirm.show(dialog, {
      title: "Trust workspace",
      message: "Approve the AWS accounts, roles and local SSO sessions shown for this workspace?",
      confirmLabel: "Trust",
    })) return
    try {
      await workspaces.trust(folder, reviewed.revision)
    } finally {
      await load()
    }
    toast.show({ variant: "success", message: "Workspace trusted" })
  }

  async function assumeWorkspace() {
    setStatus("Assuming workspace profiles…")
    try {
      const active = await workflow.assumeWorkspace(folder)
      await aws.refreshActiveCredentials()
      const latest = active.toSorted((left, right) => Date.parse(right.expiration) - Date.parse(left.expiration))[0]
      if (latest) credentials.set({ ...latest, region: latest.region ?? "" })
      toast.show({ variant: "success", message: `Assumed ${active.length} workspace ${active.length === 1 ? "profile" : "profiles"}` })
    } catch (error) {
      await load()
      throw error
    }
  }

  function showProfile(profile: WorkspaceProfile) {
    const target = binding()?.targets.find(({ alias }) => alias === profile.alias)
    const details = [
      `Account: ${profile.accountId}`,
      `Role: ${profile.roleName}`,
    ]
    if (profile.org) {
      if (description()?.kind === "shared") details.push(`Organization: ${profile.org}`)
      else if (!target) details.push(`Local SSO session: ${profile.org}`)
    }
    if (target) {
      details.push(
        `Local SSO session: ${target.sessionName}`,
        `SSO URL: ${target.startUrl}`,
        `SSO region: ${target.ssoRegion}`,
        `AWS region: ${target.region}`,
      )
    }
    return DialogAlert.show(dialog, profile.alias, details.join("\n"))
  }

  command.register(() => {
    const current = description()
    const reviewed = binding()
    const category = "Workspace"
    const canCreate = !busy() && (current ? current.root !== folder : !lookupError())
    return [
      {
        id: "workspace.back",
        title: "Back to Sessions",
        category,
        keybind: "back",
        disabled: busy(),
        onSelect: () => { if (!busy()) route.navigate({ type: "sso-select" }) },
      },
      {
        id: "workspace.create",
        title: "Create Workspace Binding Here",
        category,
        keybind: "workspace_create",
        disabled: !canCreate,
        onSelect: () => { if (canCreate) void run(() => attach()) },
      },
      {
        id: "workspace.edit",
        title: "Edit Workspace Binding",
        description: "Change the binding type or attached access set",
        category,
        keybind: "workspace_edit",
        disabled: busy() || !current,
        onSelect: () => { if (current) void run(() => attach(current)) },
      },
      {
        id: "workspace.map",
        title: "Map Shared Organization",
        description: "Organization mappings apply to all shared workspaces",
        category,
        keybind: "workspace_map",
        disabled: busy() || !organizations().length,
        onSelect: () => { if (organizations().length) void run(mapOrganization) },
      },
      {
        id: "workspace.trust",
        title: "Trust Reviewed Workspace Targets",
        category,
        keybind: "workspace_trust",
        disabled: busy() || !reviewed || reviewed.trust === "trusted",
        onSelect: () => { if (reviewed && reviewed.trust !== "trusted") void run(() => trustWorkspace(reviewed)) },
      },
      {
        id: "workspace.assume",
        title: "Assume Workspace",
        category,
        keybind: "workspace_assume",
        disabled: busy() || reviewed?.trust !== "trusted",
        onSelect: () => { if (reviewed?.trust === "trusted") void run(assumeWorkspace) },
      },
      {
        id: "workspace.refresh",
        title: "Refresh Workspace Binding",
        category,
        keybind: "refresh",
        disabled: busy(),
        onSelect: () => void run(load),
      },
      {
        id: "nav.credentials",
        title: "View Credentials",
        category: "Application",
        keybind: "credentials",
        disabled: busy(),
        onSelect: () => { if (!busy()) route.navigate({ type: "credentials" }) },
      },
    ]
  })

  const items = createMemo(() => {
    const current = description()
    const resolved = binding()
    const profiles = resolved?.targets.map((target) => ({ ...target, org: target.org ?? target.sessionName })) ?? current?.profiles ?? []
    return profiles.map((profile) => ({
      id: profile.alias,
      title: profile.alias,
      value: profile,
      subtitle: [profile.accountId, profile.roleName, profile.org].filter(Boolean).join(" · "),
    }))
  })

  return (
    <Layout
      header={<Header title="Workspace" showVersion={dimensions().width >= 48} />}
      footer={
        <Footer right={
          <KeybindHint keybind={keybind.print("command_list")} label="More" onClick={() => command.show()} />
        }>
          <KeybindHint keybind={keybind.print("back")} label="Back" onClick={() => command.trigger("workspace.back")} />
          <Show when={description()} fallback={
            <Show when={!busy() && !lookupError()}>
              <KeybindHint keybind={keybind.print("workspace_create")} label="Create" onClick={() => command.trigger("workspace.create")} />
            </Show>
          }>
            <KeybindHint keybind={keybind.print("workspace_edit")} label="Edit" onClick={() => command.trigger("workspace.edit")} />
            <Show when={description()?.root !== folder && dimensions().width >= 68}>
              <KeybindHint keybind={keybind.print("workspace_create")} label="Create here" onClick={() => command.trigger("workspace.create")} />
            </Show>
            <Show when={binding()?.trust === "trusted"}>
              <KeybindHint keybind={keybind.print("workspace_assume")} label="Assume" onClick={() => command.trigger("workspace.assume")} />
            </Show>
            <Show when={binding() && binding()?.trust !== "trusted"}>
              <KeybindHint keybind={keybind.print("workspace_trust")} label="Trust" onClick={() => command.trigger("workspace.trust")} />
            </Show>
            <Show when={organizations().length && (dimensions().width >= 54 || !binding())}>
              <KeybindHint keybind={keybind.print("workspace_map")} label="Map org" onClick={() => command.trigger("workspace.map")} />
            </Show>
          </Show>
          <Show when={lookupError() && dimensions().width >= 60}>
            <KeybindHint keybind={keybind.print("refresh")} label="Retry" onClick={() => command.trigger("workspace.refresh")} />
          </Show>
        </Footer>
      }
    >
      <box paddingLeft={1} paddingRight={1} flexShrink={0}>
        <Show when={description()} fallback={
          <Show when={!busy() && !lookupError()}>
            <text fg={theme.text}>No workspace binding found</text>
            <text fg={theme.textMuted} wrapMode="word">Create a personal or shared binding for AWS profiles in this directory.</text>
            <text fg={theme.textMuted} wrapMode="word">{folder}</text>
          </Show>
        }>
          {(current) => (
            <>
              <text fg={theme.text} wrapMode="word">{current().kind === "personal" ? "Personal" : "Shared"} · {current().name}</text>
              <text fg={theme.textMuted} wrapMode="word">{current().root}</text>
              <text fg={binding()?.trust === "trusted" ? theme.success : theme.warning}>{trustStatus()}</text>
            </>
          )}
        </Show>
        <Show when={lookupError()}>
          <text fg={theme.error} wrapMode="word">{lookupError()}</text>
        </Show>
        <Show when={status()}>
          <text fg={theme.textMuted}>{status()}</text>
        </Show>
        <Show when={actionError()}>
          <text fg={theme.error} wrapMode="word">{actionError()}</text>
        </Show>
      </box>
      <Show when={items().length}>
        <FilterableList
          title={`AWS profiles · ${keybind.print("select")} for details`}
          items={items()}
          onSelect={(item) => { if (!busy()) void showProfile(item.value) }}
          filterPlaceholder="Search profiles, accounts, organizations or roles…"
          emptyMessage="No profiles match your search."
        />
      </Show>
    </Layout>
  )
}
