import { createSignal, onCleanup, onMount, Show } from "solid-js"
import { TextAttributes } from "@opentui/core"
import { useRenderer } from "@opentui/solid"
import { useTheme } from "../context/theme"
import { useAWS } from "../context/aws"
import { useDialog, type DialogContext } from "../ui/dialog"
import { DialogBase, DialogButton, DialogFooter } from "../ui/dialog-base"
import { Spinner } from "../ui/spinner"
import { Locale } from "../util/locale"
import { copyToClipboard } from "@/util/clipboard"
import { openBrowser } from "@/util/browser"
import type { SSOSession, SSOLoginInfo } from "@awsesh/core"

export type DialogSSOLoginProps = {
  session: SSOSession
  onSuccess: () => void
  onError: (error: string) => void
  loadAccounts?: boolean
}

export function DialogSSOLogin(props: DialogSSOLoginProps) {
  const dialog = useDialog()
  const aws = useAWS()
  const { theme } = useTheme()
  const renderer = useRenderer()

  const [loginInfo, setLoginInfo] = createSignal<SSOLoginInfo | null>(null)
  const [timeRemaining, setTimeRemaining] = createSignal(0)
  const [status, setStatus] = createSignal<"loading" | "waiting" | "success" | "error">("loading")
  const [errorMessage, setErrorMessage] = createSignal("")

  const controller = new AbortController()
  const { signal } = controller
  let countdownInterval: ReturnType<typeof setInterval> | undefined

  onCleanup(() => {
    controller.abort()
    if (countdownInterval) clearInterval(countdownInterval)
  })

  onMount(async () => {
    try {
      const info = await aws.startLogin(props.session)
      signal.throwIfAborted()
      setLoginInfo(info)

      const expiresAt = info.expiresAt.getTime()
      const now = Date.now()
      const remaining = Math.floor((expiresAt - now) / 1000)
      setTimeRemaining(remaining)

      await copyToClipboard(info.userCode)
      signal.throwIfAborted()
      await openBrowser(info.verificationUriComplete)
      signal.throwIfAborted()

      countdownInterval = setInterval(() => {
        const remaining = Math.max(0, Math.ceil((expiresAt - Date.now()) / 1000))
        setTimeRemaining(remaining)
        if (!remaining) {
          props.onError("Authentication timed out")
          dialog.clear()
        }
      }, 1000)

      setStatus("waiting")
      await aws.pollForToken(props.session, info, signal)
      clearInterval(countdownInterval)
      if (props.loadAccounts !== false && !await aws.loadAccounts(props.session)) return
      signal.throwIfAborted()
      setStatus("success")
      props.onSuccess()
      dialog.clear()
    } catch (e) {
      if (signal.aborted) return
      setStatus("error")
      setErrorMessage(String(e))
      props.onError(String(e))
      dialog.clear()
    }
  })

  const handleCopy = async () => {
    const info = loginInfo()
    if (info) {
      await copyToClipboard(info.userCode)
    }
  }

  const handleCancel = () => {
    dialog.clear()
  }

  const handleLinkClick = async () => {
    if (renderer.getSelection()?.getSelectedText()) return
    const info = loginInfo()
    if (info) {
      await openBrowser(info.verificationUriComplete)
    }
  }

  return (
    <DialogBase title="Authenticate with AWS SSO">
      <Show when={status() === "loading"}>
        <box flexDirection="row" gap={1} alignItems="center" justifyContent="center">
          <Spinner />
          <text fg={theme.text}>Starting authentication...</text>
        </box>
      </Show>

      <Show when={loginInfo() && status() !== "loading"}>
        <box flexDirection="column" alignItems="center" gap={1}>
          <text fg={theme.text}>A browser window has been opened.</text>
          <text
            fg={theme.primary}
            attributes={TextAttributes.UNDERLINE}
            onMouseUp={handleLinkClick}
          >
            {loginInfo()?.verificationUri}
          </text>

          <box flexDirection="column" alignItems="center" gap={0}>
            <text fg={theme.text}>Enter this code in the browser:</text>
            <box
              borderStyle="single"
              borderColor={theme.primary}
              paddingLeft={2}
              paddingRight={2}
              marginTop={1}
              justifyContent="center"
            >
              <text fg={theme.primary} attributes={TextAttributes.BOLD}>
                {loginInfo()?.userCode}
              </text>
            </box>
            <text fg={theme.textMuted} marginTop={1}>
              Code copied to clipboard
            </text>
          </box>

          <box flexDirection="row" gap={1} alignItems="center" justifyContent="center">
            <Show when={status() === "waiting"}>
              <Spinner />
              <text fg={theme.text}>Waiting for authentication...</text>
            </Show>
            <Show when={status() === "success"}>
              <text fg={theme.success}>Authentication successful!</text>
            </Show>
            <Show when={status() === "error"}>
              <text fg={theme.error}>{errorMessage()}</text>
            </Show>
          </box>

          <Show when={timeRemaining() > 0 && status() === "waiting"}>
            <text fg={theme.textMuted}>Time remaining: {Locale.formatDuration(timeRemaining())}</text>
          </Show>
        </box>
      </Show>

      <DialogFooter align="space-between">
        <DialogButton
          label="Copy code"
          keybind="c"
          onClick={handleCopy}
        />
        <DialogButton
          label="Cancel"
          onClick={handleCancel}
        />
      </DialogFooter>
    </DialogBase>
  )
}

DialogSSOLogin.show = (
  dialog: DialogContext,
  session: SSOSession,
  onSuccess: () => void,
  onError: (error: string) => void
) => {
  dialog.replace(DialogSSOLogin, { session, onSuccess, onError })
}
