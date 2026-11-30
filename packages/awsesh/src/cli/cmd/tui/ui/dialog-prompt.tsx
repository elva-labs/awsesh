import { useTheme } from "../context/theme"
import { useKeybind } from "../context/keybind"
import { useDialog, type DialogContext } from "./dialog"
import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js"
import { DialogBase, DialogButton, DialogFooter } from "./dialog-base"
import type { InputRenderable } from "@opentui/core"

export type DialogPromptProps = {
  title: string
  description?: () => JSX.Element
  placeholder?: string
  defaultValue?: string
  value?: string
  validate?: (value: string) => void | Promise<void>
  onConfirm?: (value: string) => void
  onCancel?: () => void
}

export function DialogPrompt(props: DialogPromptProps) {
  const dialog = useDialog()
  const { theme } = useTheme()
  const keybind = useKeybind()
  const [value, setValue] = createSignal(props.value ?? "")
  const [error, setError] = createSignal("")
  let closed = false
  let validating = false
  let input: InputRenderable
  let focusTimer: ReturnType<typeof setTimeout>

  const handleSubmit = async () => {
    if (validating) return
    const finalValue = value() || props.defaultValue || ""
    if (props.validate) {
      validating = true
      try {
        await props.validate(finalValue)
      } catch (error) {
        if (!closed) setError(error instanceof Error ? error.message : String(error))
        return
      } finally {
        validating = false
      }
      if (closed || finalValue !== (value() || props.defaultValue || "")) return
    }
    props.onConfirm?.(finalValue)
    dialog.clear()
  }

  const handleCancel = () => {
    props.onCancel?.()
    dialog.clear()
  }

  onMount(() => {
    focusTimer = setTimeout(() => {
      input?.focus()
    }, 1)
  })

  onCleanup(() => {
    closed = true
    clearTimeout(focusTimer)
  })

  return (
    <DialogBase title={props.title}>
      <box gap={1}>
        {props.description?.()}
        <input
          value={value()}
          focused
          onInput={(e) => {
            setValue(e)
            setError("")
          }}
          onKeyDown={(evt) => {
            if (keybind.match("select", evt)) {
              evt.preventDefault()
              handleSubmit()
            }
          }}
          focusedBackgroundColor={theme.background}
          cursorColor={theme.primary}
          focusedTextColor={theme.text}
          placeholder={props.defaultValue || props.placeholder || "Enter value..."}
          placeholderColor={theme.textMuted}
          ref={(r) => (input = r)}
        />
        <Show when={error()}>
          <text fg={theme.error}>{error()}</text>
        </Show>
      </box>
      <DialogFooter align="right">
        <box flexDirection="row" gap={1}>
          <DialogButton
            label="Cancel"
            onClick={handleCancel}
          />
          <DialogButton
            label="Submit"
            variant="primary"
            onClick={handleSubmit}
          />
        </box>
      </DialogFooter>
    </DialogBase>
  )
}

DialogPrompt.show = (
  dialog: DialogContext,
  title: string,
  options?: Omit<DialogPromptProps, "title">
) => {
  return new Promise<string | null>((resolve) => {
    let resultValue: string | null = null
    let confirmed = false
    dialog.replace(
      DialogPrompt,
      {
        title,
        ...options,
        onConfirm: (value: string) => {
          resultValue = value
          confirmed = true
        },
        onCancel: () => {},
      },
      () => {
        resolve(confirmed ? resultValue : null)
      },
    )
  })
}
