import { describe, expect, test, beforeEach, afterEach } from "bun:test";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import path from "node:path";
import fs from "node:fs/promises";

const launcher = path.join(import.meta.dir, "../script/run-terminal.ts");
const binary = process.env.AWSESH_CLI_BINARY;

async function runCli(args: string[], env: Record<string, string>, cwd?: string) {
  const command = binary
    ? [path.resolve(binary), ...args]
    : [process.execPath, "run", launcher, ...args];
  const result = Bun.spawn(command, {
    cwd,
    env,
    stdin: "ignore",
    timeout: 10000,
    stderr: "pipe",
    stdout: "pipe",
  });

  const [stdout, stderr, exitCode] = await Promise.all([
    new Response(result.stdout).text(),
    new Response(result.stderr).text(),
    result.exited,
  ]);

  return { stdout, stderr, exitCode };
}

describe("CLI", () => {
  let homeDir: string;

  beforeEach(async () => {
    homeDir = await fs.mkdtemp(path.join(tmpdir(), "awsesh-cli-"));
  });

  afterEach(async () => {
    await fs.rm(homeDir, { recursive: true, force: true });
  });

  const testEnv = (overrides: Record<string, string> = {}) => ({
    PATH: process.env.PATH ?? "",
    SystemRoot: process.env.SystemRoot ?? process.env.SYSTEMROOT ?? "",
    HOME: homeDir,
    USERPROFILE: homeDir,
    XDG_CONFIG_HOME: path.join(homeDir, ".config"),
    XDG_DATA_HOME: path.join(homeDir, ".local", "share"),
    AWSESH_NO_BROWSER: "1",
    AWS_ENDPOINT_URL: "http://127.0.0.1:1",
    ...overrides,
  });

  describe("whoami", () => {
    test("shows no credentials message when none set", async () => {
      const { stdout, exitCode } = await runCli(["whoami"], testEnv());
      expect(exitCode).toBe(0);
      expect(stdout).toContain("No AWS credentials currently configured");
    });
  });

  describe("sessions", () => {
    test("shows no sessions message when none configured", async () => {
      const { stdout, exitCode } = await runCli(["sessions"], testEnv());
      expect(exitCode).toBe(0);
      expect(stdout).toContain("No SSO sessions configured");
    });

    test("outputs empty list as JSON", async () => {
      const { stdout, exitCode } = await runCli(["sessions", "--json"], testEnv());
      expect(exitCode).toBe(0);
      expect(JSON.parse(stdout)).toEqual([]);
    });
  });

  describe("credentials", () => {
    test("shows no credentials message when none active", async () => {
      const { stdout, exitCode } = await runCli(["credentials"], testEnv());
      expect(exitCode).toBe(0);
      expect(stdout).toContain("No active credentials");
    });

    test("outputs empty list as JSON", async () => {
      const { stdout, exitCode } = await runCli(["credentials", "--json"], testEnv());
      expect(exitCode).toBe(0);
      expect(JSON.parse(stdout)).toEqual([]);
    });
  });

  describe("auth --list", () => {
    test("shows no sessions message", async () => {
      const { stdout, exitCode } = await runCli(["auth", "--list"], testEnv());
      expect(exitCode).toBe(0);
      expect(stdout).toContain("No SSO sessions configured");
    });
  });

  describe("set (no sessions)", () => {
    test("exits with error when no sessions configured", async () => {
      const { stderr, exitCode } = await runCli(["set"], testEnv());
      expect(exitCode).toBe(1);
      expect(stderr).toContain("No SSO sessions configured");
    });
  });

  describe("root browser flag", () => {
    test("exits with error when default profile is not active", async () => {
      const { stderr, exitCode } = await runCli(["-b"], testEnv());
      expect(exitCode).toBe(1);
      expect(stderr).toContain("No active credentials found for profile 'default'");
    });

    test("keeps root behavior when --eval is also set", async () => {
      const { stderr, exitCode } = await runCli(["--eval", "-b"], testEnv());
      expect(exitCode).toBe(1);
      expect(stderr).toContain("No active credentials found for profile 'default'");
    });

    test.skipIf(process.platform === "win32")("respects browser opt-out and headless environments", async () => {
      const { XDG_CONFIG_HOME, XDG_DATA_HOME } = testEnv();
      await Bun.write(path.join(XDG_CONFIG_HOME, "awsesh/sessions/example.json"), JSON.stringify({
        name: "example",
        startUrl: "https://example.awsapps.com/start",
        ssoRegion: "us-east-1",
        defaultRegion: "us-east-1",
      }));
      await Bun.write(path.join(XDG_DATA_HOME, "awsesh/storage/credentials/active.json"), JSON.stringify([{
        profileName: "default",
        accountId: "123456789012",
        accountName: "Example",
        roleName: "Admin",
        sessionName: "example",
        expiration: "2099-01-01T00:00:00.000Z",
        isDefault: true,
      }]));
      const opener = process.platform === "darwin" ? "open" : "xdg-open";
      await fs.writeFile(path.join(homeDir, opener), '#!/bin/sh\nprintf "%s\\n" "$1" > "$BROWSER_DESTINATION.tmp" && /bin/mv "$BROWSER_DESTINATION.tmp" "$BROWSER_DESTINATION"\n', { mode: 0o700 });
      const allowed = { PATH: homeDir, DISPLAY: ":99", AWSESH_NO_BROWSER: "" };
      const expected = path.join(homeDir, "opened");
      const opened = await runCli(["-b"], testEnv({ ...allowed, BROWSER_DESTINATION: expected }));
      expect(opened.exitCode).toBe(0);
      const deadline = Date.now() + 2000;
      while (!(await Bun.file(expected).exists()) && Date.now() < deadline) await Bun.sleep(10);
      expect(await Bun.file(expected).text()).toContain("account_id=123456789012&role_name=Admin");

      const denied = path.join(homeDir, "denied");
      const disabled: Record<string, string>[] = [
        { AWSESH_NO_BROWSER: "1" },
        { CI: "1" },
      ];
      if (process.platform === "linux") disabled.push({ DISPLAY: "" });
      for (const override of disabled) {
        const result = await runCli(["-b"], testEnv({ ...allowed, BROWSER_DESTINATION: denied, ...override }));
        expect(result.exitCode).toBe(0);
      }
      expect(await Bun.file(denied).exists()).toBe(false);
    });
  });

  describe("session command", () => {
    test("requires the explicit session command", async () => {
      const { stderr, exitCode } = await runCli(["missing-session"], testEnv());
      expect(exitCode).toBe(1);
      expect(stderr).toContain("Unknown argument: missing-session");
      expect(stderr).not.toContain("\x1b[?1049h");
    });

    test("selects a session with explicit arguments", async () => {
      const { stderr, exitCode } = await runCli(["session", "missing-session", "account", "role"], testEnv());
      expect(exitCode).toBe(1);
      expect(stderr).toContain("SSO session 'missing-session' not found");
    });
  });

  describe("auth (no session)", () => {
    test("exits with error when no session specified", async () => {
      const { stderr, exitCode } = await runCli(["auth"], testEnv());
      expect(exitCode).toBe(1);
      expect(stderr).toContain("No SSO session specified");
    });

    test("exits with error for nonexistent session", async () => {
      const { stderr, exitCode } = await runCli(["auth", "nonexistent"], testEnv());
      expect(exitCode).toBe(1);
      expect(stderr).toContain("not found");
    });
  });

  describe("accounts (no sessions)", () => {
    test("exits with error when no sessions configured", async () => {
      const { stderr, exitCode } = await runCli(["accounts"], testEnv());
      expect(exitCode).toBe(1);
      expect(stderr).toContain("No SSO sessions configured");
    });
  });

  describe("help", () => {
    test("shows help with --help", async () => {
      const { stdout, exitCode } = await runCli(["--help"], testEnv());
      expect(exitCode).toBe(0);
      expect(stdout).toContain("Commands");
    });
  });

  test("quotes shell exports and formats the active account with the requested color policy", async () => {
    const startUrl = "https://example.awsapps.com/start";
    const expiresAt = new Date(Date.now() + 3600000);
    const environment = testEnv({ TZ: "UTC" });
    const tokenKey = createHash("sha256").update(startUrl).digest("hex").slice(0, 16);
    await Bun.write(path.join(environment.XDG_CONFIG_HOME, "awsesh/sessions/example.json"), JSON.stringify({
      name: "example",
      startUrl,
      ssoRegion: "us-east-1",
      defaultRegion: "eu-north-1",
    }));
    await Bun.write(path.join(environment.XDG_DATA_HOME, `awsesh/storage/token/${tokenKey}.json`), JSON.stringify({
      token: "fixture-token",
      startUrl,
      expiresAt,
    }));
    const server = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      fetch(request) {
        switch (new URL(request.url).pathname) {
          case "/assignment/accounts":
            return Response.json({ accountList: [
              { accountId: "123456789013", accountName: "Fleet-Portal" },
              { accountId: "123456789012", accountName: "Fleet Pórtal" },
              { accountId: "123456789014", accountName: "Åland" },
            ] });
          case "/assignment/roles":
            return Response.json({ roleList: [{ roleName: "Ops::Nordic" }] });
          case "/federation/credentials":
            return Response.json({ roleCredentials: {
              accessKeyId: "fixture-key",
              secretAccessKey: "fixture-secret",
              sessionToken: "fixture's-token",
              expiration: expiresAt.getTime(),
            } });
          default:
            return new Response("Unexpected fixture request", { status: 404 });
        }
      },
    });
    try {
      const serviceEnv = testEnv({ AWS_ENDPOINT_URL: server.url.href });
      const accounts = await runCli(["accounts", "example", "--json"], serviceEnv);
      expect(accounts.exitCode).toBe(0);
      expect(JSON.parse(accounts.stdout)).toMatchObject([
        { name: "Åland" }, { name: "Fleet Pórtal" }, { name: "Fleet-Portal" },
      ]);
      const missing = await runCli(["session", "example", "Fleet Portal", "Ops::Nordic"], serviceEnv);
      expect(missing.exitCode).toBe(1);
      expect(missing.stderr).toContain("Account 'Fleet Portal' not found");
      const wrongCase = await runCli(["session", "example", "Fleet Pórtal", "ops::nordic"], serviceEnv);
      expect(wrongCase.exitCode).toBe(1);
      expect(wrongCase.stderr).toContain("Role 'ops::nordic' not found");
      const { stdout, stderr, exitCode } = await runCli(
        ["--eval", "session", "example", "Fleet Pórtal", "Ops::Nordic"],
        serviceEnv,
      );
      expect(stderr).toBe("");
      expect(exitCode).toBe(0);
      expect(stdout).toContain("export AWS_SESSION_TOKEN='fixture'\"'\"'s-token'");
      expect(stdout).toContain(`export AWS_SESSION_EXPIRATION='${expiresAt.toISOString()}'`);
      expect(stdout).toContain("export AWS_REGION='eu-north-1'");
      expect(stdout).not.toContain("\x1b[");

      const colored = await runCli(["whoami"], testEnv({ FORCE_COLOR: "1" }));
      expect(colored.exitCode).toBe(0);
      expect(colored.stdout).toContain("\x1b[");
      const plain = await runCli(["whoami"], testEnv({ FORCE_COLOR: "1", NO_COLOR: "1" }));
      expect(plain.exitCode).toBe(0);
      expect(plain.stdout).not.toContain("\x1b[");
      for (const field of ["example", "Fleet Pórtal", "123456789012", "Ops::Nordic", "eu-north-1"]) {
        expect(plain.stdout).toContain(field);
      }
      expect(plain.stdout).not.toContain("Profile");

      const set = await runCli(["set", "example", "Fleet Pórtal", "ops::nordic", "--json"], serviceEnv);
      expect(set.exitCode).toBe(0);
      expect(set.stderr).toBe("");
      expect(JSON.parse(set.stdout)).toMatchObject({ accountName: "Fleet Pórtal", roleName: "Ops::Nordic" });
    } finally {
      server.stop(true);
    }
  });

  test("exports non-empty AWS_REGION in --eval mode without -r using preferred region or ssoRegion fallback", async () => {
    const startUrl = "https://region-fallback.awsapps.com/start";
    const expiresAt = new Date(Date.now() + 3600000);
    const environment = testEnv({ TZ: "UTC" });
    const tokenKey = createHash("sha256").update(startUrl).digest("hex").slice(0, 16);
    await Bun.write(path.join(environment.XDG_CONFIG_HOME, "awsesh/sessions/fallback.json"), JSON.stringify({
      name: "fallback",
      startUrl,
      ssoRegion: "eu-central-1",
      defaultRegion: "",
    }));
    await Bun.write(path.join(environment.XDG_DATA_HOME, `awsesh/storage/token/${tokenKey}.json`), JSON.stringify({
      token: "fixture-token",
      startUrl,
      expiresAt,
    }));
    const server = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      fetch(request) {
        switch (new URL(request.url).pathname) {
          case "/assignment/accounts":
            return Response.json({ accountList: [{ accountId: "123456789012", accountName: "Dev" }] });
          case "/assignment/roles":
            return Response.json({ roleList: [{ roleName: "Developer" }] });
          case "/federation/credentials":
            return Response.json({ roleCredentials: {
              accessKeyId: "fixture-key",
              secretAccessKey: "fixture-secret",
              sessionToken: "fixture-token",
              expiration: expiresAt.getTime(),
            } });
          default:
            return new Response("Unexpected fixture request", { status: 404 });
        }
      },
    });
    try {
      const serviceEnv = testEnv({ AWS_ENDPOINT_URL: server.url.href });
      const fallbackEval = await runCli(["-e", "session", "fallback", "Dev", "Developer"], serviceEnv);
      expect(fallbackEval.exitCode).toBe(0);
      expect(fallbackEval.stderr).toBe("");
      expect(fallbackEval.stdout).toContain("export AWS_REGION='eu-central-1'");

      await Bun.write(
        path.join(environment.XDG_DATA_HOME, "awsesh/storage/preference/preferred-regions.json"),
        JSON.stringify({ fallback: { "123456789012": "eu-north-1" } }),
      );
      const preferredEval = await runCli(["-e", "set", "fallback", "Dev", "Developer"], serviceEnv);
      expect(preferredEval.exitCode).toBe(0);
      expect(preferredEval.stderr).toBe("");
      expect(preferredEval.stdout).toContain("export AWS_REGION='eu-north-1'");
    } finally {
      server.stop(true);
    }
  });

  test("resolves accounts by 12-digit --account-id and disambiguates with --start-url", async () => {
    const startUrlA = "https://org-a.awsapps.com/start";
    const startUrlB = "https://org-b.awsapps.com/start";
    const expiresAt = new Date(Date.now() + 3600000);
    const environment = testEnv({ TZ: "UTC" });
    const keyA = createHash("sha256").update(startUrlA).digest("hex").slice(0, 16);
    const keyB = createHash("sha256").update(startUrlB).digest("hex").slice(0, 16);
    await Bun.write(path.join(environment.XDG_CONFIG_HOME, "awsesh/sessions/org-a.json"), JSON.stringify({
      name: "org-a",
      startUrl: startUrlA,
      ssoRegion: "eu-north-1",
      defaultRegion: "eu-north-1",
    }));
    await Bun.write(path.join(environment.XDG_CONFIG_HOME, "awsesh/sessions/org-b.json"), JSON.stringify({
      name: "org-b",
      startUrl: startUrlB,
      ssoRegion: "us-east-1",
      defaultRegion: "us-west-2",
    }));
    await Bun.write(path.join(environment.XDG_DATA_HOME, `awsesh/storage/token/${keyA}.json`), JSON.stringify({
      token: "token-a",
      startUrl: startUrlA,
      expiresAt,
    }));
    await Bun.write(path.join(environment.XDG_DATA_HOME, `awsesh/storage/token/${keyB}.json`), JSON.stringify({
      token: "token-b",
      startUrl: startUrlB,
      expiresAt,
    }));

    const server = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      fetch(request) {
        const token = request.headers.get("x-amz-sso_bearer_token");
        switch (new URL(request.url).pathname) {
          case "/assignment/accounts":
            if (token === "token-a") {
              return Response.json({ accountList: [
                { accountId: "111111111111", accountName: "Shared" },
                { accountId: "222222222222", accountName: "Only-A" },
              ] });
            }
            return Response.json({ accountList: [
              { accountId: "111111111111", accountName: "Shared-B" },
              { accountId: "333333333333", accountName: "Only-B" },
            ] });
          case "/assignment/roles":
            return Response.json({ roleList: [{ roleName: "Admin" }] });
          case "/federation/credentials":
            return Response.json({ roleCredentials: {
              accessKeyId: token === "token-a" ? "KEY-A" : "KEY-B",
              secretAccessKey: "secret",
              sessionToken: "sess-tok",
              expiration: expiresAt.getTime(),
            } });
          default:
            return new Response("Unexpected request", { status: 404 });
        }
      },
    });
    try {
      const serviceEnv = testEnv({ AWS_ENDPOINT_URL: server.url.href });

      // Invalid account ID fails cleanly.
      const invalid = await runCli(["session", "--account-id", "1234", "--role", "Admin"], serviceEnv);
      expect(invalid.exitCode).toBe(1);
      expect(invalid.stderr).toContain("Invalid AWS account ID");

      // Auto-discovers org-b from cold cache without passing a local session name.
      const autoB = await runCli(["-e", "session", "--account-id", "333333333333", "Admin"], serviceEnv);
      expect(autoB.exitCode).toBe(0);
      expect(autoB.stderr).toBe("");
      expect(autoB.stdout).toContain("export AWSESH_SESSION_NAME='org-b'");
      expect(autoB.stdout).toContain("export AWSESH_ACCOUNT_ID='333333333333'");
      expect(autoB.stdout).toContain("export AWS_REGION='us-west-2'");
      expect(autoB.stdout).toContain("export AWS_ACCESS_KEY_ID='KEY-B'");

      // Ambiguous account across both orgs fails and prompts for --start-url.
      const ambiguous = await runCli(["session", "--account-id", "111111111111", "--role", "Admin"], serviceEnv);
      expect(ambiguous.exitCode).toBe(1);
      expect(ambiguous.stderr).toContain("matches multiple local SSO sessions");

      // --start-url (with trailing slash) disambiguates cleanly in `set --json` using --account alias.
      const disambiguated = await runCli(
        ["set", "--account", "111111111111", "--start-url", `${startUrlA}/`, "--role", "Admin", "--json"],
        serviceEnv,
      );
      expect(disambiguated.exitCode).toBe(0);
      expect(JSON.parse(disambiguated.stdout)).toMatchObject({
        sessionName: "org-a",
        accountId: "111111111111",
        roleName: "Admin",
        region: "eu-north-1",
      });

      // Missing SSO organization prints a clear setup error.
      const unknownOrg = await runCli(
        ["session", "--account-id", "111111111111", "--start-url", "https://missing.awsapps.com/start", "--role", "Admin"],
        serviceEnv,
      );
      expect(unknownOrg.exitCode).toBe(1);
      expect(unknownOrg.stderr).toContain("No local SSO session configured for");

      // Positional 12-digit account ID also matches in `session <sso> <account-id> <role>`.
      const positionalId = await runCli(["-e", "session", "org-a", "222222222222", "Admin"], serviceEnv);
      expect(positionalId.exitCode).toBe(0);
      expect(positionalId.stdout).toContain("export AWSESH_ACCOUNT_NAME='Only-A'");
    } finally {
      server.stop(true);
    }
  });

  test("awsesh exec injects scoped credentials without mutating ~/.aws/credentials or whoami", async () => {
    const startUrl = "https://exec-org.awsapps.com/start";
    const expiresAt = new Date(Date.now() + 3600000);
    const environment = testEnv({ TZ: "UTC" });
    const tokenKey = createHash("sha256").update(startUrl).digest("hex").slice(0, 16);
    await Bun.write(path.join(environment.XDG_CONFIG_HOME, "awsesh/sessions/exec-org.json"), JSON.stringify({
      name: "exec-org",
      startUrl,
      ssoRegion: "eu-north-1",
      defaultRegion: "eu-north-1",
    }));
    await Bun.write(path.join(environment.XDG_DATA_HOME, `awsesh/storage/token/${tokenKey}.json`), JSON.stringify({
      token: "exec-token",
      startUrl,
      expiresAt,
    }));

    const server = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      fetch(request) {
        const url = new URL(request.url);
        switch (url.pathname) {
          case "/assignment/accounts":
            return Response.json({ accountList: [
              { accountId: "123456789012", accountName: "Apps-Dev" },
            ] });
          case "/assignment/roles":
            return Response.json({ roleList: [{ roleName: "AWSAdministratorAccess" }] });
          case "/federation/credentials":
            if (url.searchParams.get("role_name") !== "AWSAdministratorAccess") {
              return new Response("Forbidden", { status: 403 });
            }
            return Response.json({ roleCredentials: {
              accessKeyId: "ASIA-SCOPED-KEY",
              secretAccessKey: "scoped-secret",
              sessionToken: "scoped-session-token",
              expiration: expiresAt.getTime(),
            } });
          default:
            return new Response("Unexpected request", { status: 404 });
        }
      },
    });
    try {
      const credentialsFile = path.join(homeDir, ".aws", "credentials");
      const serviceEnv = testEnv({
        AWS_ENDPOINT_URL: server.url.href,
        AWS_PROFILE: "stale-prod-profile",
        AWS_CONFIG_FILE: "/tmp/stale-config",
      });

      const inspectScript =
        "console.log(JSON.stringify({ key: process.env.AWS_ACCESS_KEY_ID, secret: process.env.AWS_SECRET_ACCESS_KEY, token: process.env.AWS_SESSION_TOKEN, region: process.env.AWS_REGION, defaultRegion: process.env.AWS_DEFAULT_REGION, accountId: process.env.AWS_ACCOUNT_ID, profile: process.env.AWS_PROFILE ?? null, configFile: process.env.AWS_CONFIG_FILE ?? null }))";
      const result = await runCli(
        [
          "exec",
          "--account",
          "123456789012",
          "--role",
          "AWSAdministratorAccess",
          "--region",
          "eu-west-1",
          "--",
          process.execPath,
          "-e",
          inspectScript,
        ],
        serviceEnv,
      );
      expect(result.exitCode).toBe(0);
      expect(result.stderr).toContain("awsesh: 123456789012 (AWSAdministratorAccess, eu-west-1)");
      expect(JSON.parse(result.stdout)).toEqual({
        key: "ASIA-SCOPED-KEY",
        secret: "scoped-secret",
        token: "scoped-session-token",
        region: "eu-west-1",
        defaultRegion: "eu-west-1",
        accountId: "123456789012",
        profile: null,
        configFile: null,
      });

      // ~/.aws/credentials and `awsesh whoami` remain completely untouched.
      expect(await Bun.file(credentialsFile).exists()).toBe(false);
      const whoami = await runCli(["whoami"], testEnv());
      expect(whoami.exitCode).toBe(0);
      expect(whoami.stdout).toContain("No AWS credentials currently configured");

      // --quiet suppresses stderr banner and child exit status is preserved.
      const exitResult = await runCli(
        [
          "exec",
          "--quiet",
          "--account-id",
          "123456789012",
          "--role",
          "AWSAdministratorAccess",
          "--",
          process.execPath,
          "-e",
          "process.exit(42)",
        ],
        serviceEnv,
      );
      expect(exitResult.exitCode).toBe(42);
      expect(exitResult.stderr).toBe("");

      // Invalid role lists available roles cleanly.
      const badRole = await runCli(
        [
          "exec",
          "--account-id",
          "123456789012",
          "--role",
          "NonExistentRole",
          "--",
          process.execPath,
          "-e",
          "process.exit(0)",
        ],
        serviceEnv,
      );
      expect(badRole.exitCode).toBe(1);
      expect(badRole.stderr).toContain("Role 'NonExistentRole' not found");
      expect(badRole.stderr).toContain("AWSAdministratorAccess");
    } finally {
      server.stop(true);
    }
  });

  test("discovers awsesh.toml, shares trust across git worktrees, and blocks tampered targets", async () => {
    const startUrl = "https://repo-org.awsapps.com/start";
    const expiresAt = new Date(Date.now() + 3600000);
    const environment = testEnv({ TZ: "UTC" });
    const tokenKey = createHash("sha256").update(startUrl).digest("hex").slice(0, 16);
    await Bun.write(path.join(environment.XDG_CONFIG_HOME, "awsesh/sessions/repo-org.json"), JSON.stringify({
      name: "repo-org",
      startUrl,
      ssoRegion: "eu-north-1",
      defaultRegion: "eu-north-1",
    }));
    await Bun.write(path.join(environment.XDG_DATA_HOME, `awsesh/storage/token/${tokenKey}.json`), JSON.stringify({
      token: "repo-token",
      startUrl,
      expiresAt,
    }));

    // Create a repo with awsesh.toml and a linked git worktree (like an AI agent worktree).
    const repoDir = path.join(homeDir, "monorepo");
    const nestedDir = path.join(repoDir, "apps/web");
    const wtGitDir = path.join(repoDir, ".git/worktrees/agent-1");
    const worktreeDir = path.join(homeDir, "worktree-agent-1");
    await fs.mkdir(nestedDir, { recursive: true });
    await fs.mkdir(wtGitDir, { recursive: true });
    await fs.mkdir(worktreeDir, { recursive: true });
    await Bun.write(path.join(wtGitDir, "commondir"), "../..\n");
    await Bun.write(path.join(worktreeDir, ".git"), `gitdir: ${wtGitDir}\n`);

    const tomlConfig = `
[defaults]
start_url = "${startUrl}"
sso_region = "eu-north-1"
region = "eu-north-1"

[targets.dev]
account_id = "123456789012"
role = "AWSAdministratorAccess"

[targets.prod]
account_id = "987654321098"
role = "ReadOnly"
region = "eu-west-1"
`;
    await Bun.write(path.join(repoDir, "awsesh.toml"), tomlConfig);
    await Bun.write(path.join(worktreeDir, "awsesh.toml"), tomlConfig);

    const server = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      fetch(request) {
        const url = new URL(request.url);
        switch (url.pathname) {
          case "/assignment/accounts":
            return Response.json({ accountList: [
              { accountId: "123456789012", accountName: "Apps-Dev" },
              { accountId: "987654321098", accountName: "Apps-Prod" },
            ] });
          case "/assignment/roles":
            return Response.json({ roleList: [
              { roleName: "AWSAdministratorAccess" },
              { roleName: "ReadOnly" },
            ] });
          case "/federation/credentials":
            return Response.json({ roleCredentials: {
              accessKeyId: `KEY-${url.searchParams.get("role_name")}`,
              secretAccessKey: "repo-secret",
              sessionToken: "repo-session-token",
              expiration: expiresAt.getTime(),
            } });
          default:
            return new Response("Unexpected request", { status: 404 });
        }
      },
    });
    try {
      const serviceEnv = testEnv({ AWS_ENDPOINT_URL: server.url.href });

      // Untrusted target fails cleanly in non-TTY mode (headless agent).
      const untrusted = await runCli(
        ["exec", "dev", "--", process.execPath, "-e", "console.log('ran')"],
        serviceEnv,
        nestedDir,
      );
      expect(untrusted.exitCode).toBe(1);
      expect(untrusted.stderr).toContain("Target 'dev' in awsesh.toml is not trusted yet");
      expect(untrusted.stderr).toContain("awsesh trust");

      // Inspect trust status as JSON.
      const beforeList = await runCli(["trust", "--list", "--json"], serviceEnv, nestedDir);
      expect(beforeList.exitCode).toBe(0);
      expect(JSON.parse(beforeList.stdout).targets).toMatchObject([
        { name: "dev", status: "untrusted" },
        { name: "prod", status: "untrusted" },
      ]);

      // Approve targets in main repo checkout.
      const approved = await runCli(["trust", "--yes"], serviceEnv, repoDir);
      expect(approved.exitCode).toBe(0);
      expect(approved.stdout).toContain("Trusted 2 targets");

      // Running in the linked git worktree is immediately trusted and injects scoped env!
      const inspectScript =
        "console.log(JSON.stringify({ key: process.env.AWS_ACCESS_KEY_ID, region: process.env.AWS_REGION, accountId: process.env.AWS_ACCOUNT_ID, role: process.env.AWSESH_ROLE_NAME }))";
      const wtExec = await runCli(
        ["exec", "dev", "--", process.execPath, "-e", inspectScript],
        serviceEnv,
        worktreeDir,
      );
      expect(wtExec.exitCode).toBe(0);
      expect(wtExec.stderr).toContain("awsesh: dev -> 123456789012 (AWSAdministratorAccess, eu-north-1)");
      expect(JSON.parse(wtExec.stdout)).toEqual({
        key: "KEY-AWSAdministratorAccess",
        region: "eu-north-1",
        accountId: "123456789012",
        role: "AWSAdministratorAccess",
      });

      // CLI flags override role/region cleanly.
      const overridden = await runCli(
        ["exec", "dev", "--role", "ReadOnly", "--region", "eu-central-1", "--quiet", "--", process.execPath, "-e", inspectScript],
        serviceEnv,
        worktreeDir,
      );
      expect(overridden.exitCode).toBe(0);
      expect(overridden.stderr).toBe("");
      expect(JSON.parse(overridden.stdout)).toEqual({
        key: "KEY-ReadOnly",
        region: "eu-central-1",
        accountId: "123456789012",
        role: "ReadOnly",
      });

      // `--target` works in `awsesh session -e` and `awsesh set --json` using the shared worktree trust!
      const sessionTarget = await runCli(["-e", "session", "--target", "dev"], serviceEnv, worktreeDir);
      expect(sessionTarget.exitCode).toBe(0);
      expect(sessionTarget.stderr).toBe("");
      expect(sessionTarget.stdout).toContain("export AWS_REGION='eu-north-1'");
      expect(sessionTarget.stdout).toContain("export AWSESH_ACCOUNT_ID='123456789012'");
      expect(sessionTarget.stdout).toContain("export AWSESH_ROLE_NAME='AWSAdministratorAccess'");

      const setTarget = await runCli(["set", "--target", "prod", "--json"], serviceEnv, worktreeDir);
      expect(setTarget.exitCode).toBe(0);
      expect(JSON.parse(setTarget.stdout)).toMatchObject({
        accountId: "987654321098",
        roleName: "ReadOnly",
        region: "eu-west-1",
      });

      const conflict = await runCli(["session", "--target", "dev", "--account-id", "123456789012"], serviceEnv, worktreeDir);
      expect(conflict.exitCode).toBe(1);
      expect(conflict.stderr).toContain("Specify either --target or --account-id, not both");

      // Modifying dev's account_id in the worktree invalidates trust immediately!
      await Bun.write(
        path.join(worktreeDir, "awsesh.toml"),
        tomlConfig.replace("123456789012", "999999999999"),
      );
      const tampered = await runCli(
        ["exec", "dev", "--", process.execPath, "-e", "console.log('should-not-run')"],
        serviceEnv,
        worktreeDir,
      );
      expect(tampered.exitCode).toBe(1);
      expect(tampered.stderr).toContain("has changed since it was last approved");

      // Revoking trust removes saved approvals.
      const revoked = await runCli(["trust", "--revoke"], serviceEnv, repoDir);
      expect(revoked.exitCode).toBe(0);
      expect(revoked.stdout).toContain("Revoked trust");
      const afterRevoke = await runCli(["trust", "--list", "--json"], serviceEnv, repoDir);
      expect(JSON.parse(afterRevoke.stdout).targets[0].status).toBe("untrusted");
    } finally {
      server.stop(true);
    }
  });
});
