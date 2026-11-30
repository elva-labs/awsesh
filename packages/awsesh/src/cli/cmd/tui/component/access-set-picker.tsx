import { createWorkflow, type Account, type ProfileBinding, type SSOSession } from "@awsesh/core"
import { useAwsesh } from "../context/awsesh"
import { DialogSSOLogin } from "./dialog-sso-login"
import { useDialog } from "../ui/dialog"
import { DialogSelect, type DialogSelectOption } from "../ui/dialog-select"

export function useAccessSetPicker() {
  const awsesh = useAwsesh()
  const dialog = useDialog()
  const workflow = createWorkflow(awsesh)

  function select<T>(title: string, options: DialogSelectOption<T>[], current?: T, placeholder?: string) {
    return new Promise<T | undefined>((resolve) => {
      dialog.replaceRender(
        () => <DialogSelect
          title={title}
          options={options}
          current={current}
          placeholder={placeholder}
          onSelect={({ value }) => {
            resolve(value)
            dialog.clear()
          }}
        />,
        () => resolve(undefined),
      )
    })
  }

  function signIn(session: SSOSession) {
    return new Promise<boolean>((resolve, reject) => {
      dialog.replace(DialogSSOLogin, {
        session,
        loadAccounts: false,
        onSuccess: () => resolve(true),
        onError: (error) => reject(new Error(error)),
      }, () => resolve(false))
    })
  }

  async function selectWithRefresh<T>(
    title: string,
    subject: string,
    options: () => DialogSelectOption<T>[],
    current: () => T | undefined,
    refresh: () => Promise<void>,
  ) {
    for (;;) {
      const choices = options()
      const result = await select<T | null>(title, [
        ...choices,
        { title: `Refresh ${subject}`, value: null, category: "Actions" },
      ], current(), choices.length ? `Search ${subject}` : `No ${subject} available`)
      if (result !== null) return result
      await refresh()
    }
  }

  async function pickBinding(
    profiles: readonly ProfileBinding[],
    current: ProfileBinding | undefined,
    setStatus: (status: string) => void,
  ): Promise<Omit<ProfileBinding, "alias"> | undefined> {
    const sessions = await awsesh.sessions.list()
    if (!sessions.length) throw new Error("Add an SSO session on the Sessions screen first.")
    const sessionName = await select("Choose SSO session", sessions.map((session) => ({
      title: session.name,
      description: session.startUrl,
      value: session.name,
    })), current?.sessionName, "Search sessions")
    const session = sessions.find(({ name }) => name === sessionName)
    if (!session) return

    if (!await awsesh.tokens.get(session.startUrl) && !await signIn(session)) return

    let accounts = (await workflow.cachedAccounts(session))?.accounts ?? []
    const refreshAccounts = async () => {
      setStatus("Loading AWS accounts…")
      accounts = (await workflow.refreshAccounts(session.name)).accounts
    }
    if (!accounts.length) await refreshAccounts()
    const occupiedAccounts = new Set(profiles.filter(({ alias }) => alias !== current?.alias).map(({ accountId }) => accountId))
    const previousAccount = current?.sessionName === session.name ? current.accountId : undefined
    const account = await selectWithRefresh<Account>(
      "Choose AWS account",
      "accounts",
      () => accounts.filter(({ accountId }) => !occupiedAccounts.has(accountId)).map((account) => ({
        title: account.name,
        footer: account.accountId,
        value: account,
      })),
      () => accounts.find(({ accountId }) => accountId === previousAccount),
      refreshAccounts,
    )
    if (!account) return

    let roles = account.roles
    const refreshRoles = async () => {
      setStatus("Loading IAM roles…")
      roles = await workflow.fetchRoles(session, account.accountId)
    }
    if (!account.rolesLoaded) await refreshRoles()
    const roleName = await selectWithRefresh<string>(
      "Choose IAM role",
      "roles",
      () => roles.map((role) => ({ title: role, value: role })),
      () => previousAccount === account.accountId ? current?.roleName : undefined,
      refreshRoles,
    )
    if (!roleName) return
    return { sessionName: session.name, accountId: account.accountId, roleName }
  }

  return { select, pickBinding }
}
