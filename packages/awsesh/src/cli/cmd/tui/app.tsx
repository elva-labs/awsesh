import fs from "node:fs/promises";
import { createCliRenderer } from "@opentui/core";
import { render, useTerminalDimensions, useRenderer, useKeyboard } from "@opentui/solid";
import { copyToClipboard } from "@/util/clipboard";
import { Switch, Match } from "solid-js";
import { RouteProvider, useRoute } from "./context/route";
import { AwseshProvider } from "./context/awsesh";
import { AWSProvider } from "./context/aws";
import { ExitProvider, useExit } from "./context/exit";
import { ThemeProvider, useTheme } from "./context/theme";
import { KVProvider } from "./context/kv";
import { ConfigProvider } from "./context/config";
import { KeybindProvider } from "./context/keybind";
import { CommandProvider } from "./context/command";
import { MigrationProvider } from "./context/migration";
import { UseWslCredentialsProvider } from "./context/use-wsl-credentials";
import { CredentialsProvider } from "./context/credentials";
import { DialogProvider } from "./ui/dialog";
import { ToastProvider, useToast } from "./ui/toast";
import { SessionListScreen } from "./routes/session-list";
import { AccountListScreen } from "./routes/account-list";
import { CredentialsScreen } from "./routes/credentials";
import { AccessSetsScreen } from "./routes/access-sets";
import { WorkspaceScreen } from "./routes/workspace";
import { getAwsesh } from "@/instance";
import { printSessionInfo } from "@/util/styled-output";
import { wereCredentialsSet, getCapturedEvalEnvironment } from "./context/session-state";

function App() {
  const route = useRoute();
  const { theme } = useTheme();
  const dimensions = useTerminalDimensions();
  const renderer = useRenderer();
  const toast = useToast();
  const exit = useExit();

  useKeyboard((evt) => {
    if (evt.ctrl && evt.name === "c") {
      evt.preventDefault();
      exit();
    }
  });

  renderer.console.onCopySelection = async (text: string) => {
    if (!text || text.length === 0) return;
    renderer.copyToClipboardOSC52(text);
    await copyToClipboard(text);
    toast.show({ message: "Copied to clipboard", variant: "info" });
    renderer.clearSelection();
  };

  return (
    <box
      width={dimensions().width}
      height={dimensions().height}
      backgroundColor={theme.background}
      onMouseUp={async () => {
        const text = renderer.getSelection()?.getSelectedText();
        if (text && text.length > 0) {
          renderer.copyToClipboardOSC52(text);
          await copyToClipboard(text);
          toast.show({ message: "Copied to clipboard", variant: "info" });
          renderer.clearSelection();
        }
      }}
    >
      <Switch
        fallback={
          <box>
            <text fg={theme.error}>Unknown route: {route.data.type}</text>
          </box>
        }
      >
        <Match when={route.data.type === "sso-select"}>
          <SessionListScreen />
        </Match>
        <Match when={route.data.type === "account-select"}>
          <AccountListScreen />
        </Match>
        <Match when={route.data.type === "credentials"}>
          <CredentialsScreen />
        </Match>
        <Match when={route.data.type === "access-sets"}>
          <AccessSetsScreen />
        </Match>
        <Match when={route.data.type === "workspace"}>
          <WorkspaceScreen />
        </Match>
      </Switch>
    </box>
  );
}

async function captureEvalOutputIfRequested(): Promise<boolean> {
  const captureFile = process.env.AWSESH_TUI_EVAL_CAPTURE_FILE;
  if (!captureFile) return false;

  if (wereCredentialsSet()) {
    const captured = getCapturedEvalEnvironment();
    if (captured) {
      await fs.writeFile(captureFile, JSON.stringify(captured), "utf-8");
    }
  }

  return true;
}

async function printLastSetCredential(): Promise<void> {
  if (await captureEvalOutputIfRequested()) return;
  if (!wereCredentialsSet()) return

  const awsesh = getAwsesh();
  const lastSet = await awsesh.lastSetCredential.get();
  if (lastSet) {
    printSessionInfo({
      sessionName: lastSet.sessionName,
      accountName: lastSet.accountName,
      accountId: lastSet.accountId,
      roleName: lastSet.roleName,
      region: lastSet.region ?? "unknown",
      profileName: lastSet.profileName,
    });
  }
}

export async function tui(): Promise<void> {
  const renderer = await createCliRenderer({
    targetFps: 60,
    gatherStats: false,
    exitOnCtrlC: false,
    useKittyKeyboard: {},
    consoleOptions: {
      keyBindings: [{ name: "y", ctrl: true, action: "copy-selection" }],
      onCopySelection: (text) => {
        copyToClipboard(text).catch((error) => {
          console.error(`Failed to copy console selection to clipboard: ${error}`);
        });
      },
    },
  });

  try {
    await render(
      () => (
        <ExitProvider>
          <KVProvider>
            <ConfigProvider>
              <RouteProvider>
                <ThemeProvider>
                  <KeybindProvider>
                    <AwseshProvider>
                      <AWSProvider>
                        <CredentialsProvider>
                          <ToastProvider>
                            <DialogProvider>
                              <MigrationProvider>
                                <UseWslCredentialsProvider>
                                  <CommandProvider>
                                    <App />
                                  </CommandProvider>
                                </UseWslCredentialsProvider>
                              </MigrationProvider>
                            </DialogProvider>
                          </ToastProvider>
                        </CredentialsProvider>
                      </AWSProvider>
                    </AwseshProvider>
                  </KeybindProvider>
                </ThemeProvider>
              </RouteProvider>
            </ConfigProvider>
          </KVProvider>
        </ExitProvider>
      ),
      renderer,
    );
  } catch (error) {
    renderer.destroy();
    await renderer.closed.catch(() => {});
    throw error;
  }

  await renderer.closed;
  await printLastSetCredential();
}
