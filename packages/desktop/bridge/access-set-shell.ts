import path from "node:path"
import { awsesh, resolveAccessSet } from "./workflow"

function credentialCommand(): string[] {
  const compiled = /^(\/\$bunfs\/|[A-Za-z]:[\\/]~BUN[\\/])/.test(Bun.main)
  const command = compiled ? [process.execPath] : [process.execPath, "run", Bun.main]
  return [...command, "access-set-credentials"]
}

function interactiveShell(): string[] {
  if (process.platform === "win32") return [process.env.ComSpec || "cmd.exe", "/D"]
  const shell = process.env.SHELL || "/bin/sh"
  switch (path.basename(shell)) {
    case "zsh": return [shell, "-dfi"]
    case "bash": return [shell, "--noprofile", "--norc", "-i"]
    case "fish": return [shell, "--no-config", "-i"]
    case "sh":
    case "dash":
    case "ksh": return [shell, "-i"]
    default: return ["/bin/sh", "-i"]
  }
}

export async function runAccessSetCommand(operation: string, argument: string) {
  if (operation === "access-set-credentials") {
    console.log(JSON.stringify(await awsesh.profileSets.credentialProcess(argument)))
    return
  }
  const set = await resolveAccessSet(argument)
  const environment = { ...process.env }
  delete environment.ENV
  delete environment.BASH_ENV
  process.exitCode = await awsesh.profileSets.withEnvironment(
    set.profiles,
    { credentialCommand: credentialCommand(), env: environment },
    async (env) => {
      console.log(`Access set: ${set.name}`)
      console.log(`AWS profiles: ${set.profiles.map(({ alias }) => alias).join(", ")}`)
      console.log("Use --profile on each AWS command, for example:")
      console.log(`  aws sts get-caller-identity --profile ${set.profiles[0].alias}`)
      console.log("If a login has expired, sign in to the corresponding organization in Sesh.")
      const shell = Bun.spawn(interactiveShell(), { env, stdin: "inherit", stdout: "inherit", stderr: "inherit" })
      // The terminal delivers Ctrl+C to the foreground process group on Unix.
      // Keep this parent alive to clean up the temporary files when the shell exits.
      const interrupt = () => {}
      const terminate = () => shell.kill("SIGTERM")
      const hangup = () => shell.kill("SIGHUP")
      process.on("SIGINT", interrupt)
      process.on("SIGTERM", terminate)
      if (process.platform !== "win32") process.on("SIGHUP", hangup)
      try {
        return await shell.exited
      } finally {
        process.off("SIGINT", interrupt)
        process.off("SIGTERM", terminate)
        if (process.platform !== "win32") process.off("SIGHUP", hangup)
      }
    },
  )
}
