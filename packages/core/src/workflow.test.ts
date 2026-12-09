import { describe, expect, test, beforeEach, afterEach } from "bun:test";
import path from "node:path";
import os from "node:os";
import fs from "node:fs/promises";
import { Credentials, createAwsesh, createWorkflow } from "@awsesh/core";
import type { SSOSession, RoleCredentials, ActiveCredential } from "@awsesh/core";

describe("Full Workflow", () => {
  let tempConfigDir: string;
  let tempDataDir: string;
  let tempAwsDir: string;
  let awsesh: ReturnType<typeof createAwsesh>;
  let workflowSdk: ReturnType<typeof createAwsesh>;
  let server: ReturnType<typeof Bun.serve>;
  let previousPortal: string | undefined;
  let previousOidc: string | undefined;

  beforeEach(async () => {
    const baseDir = await fs.mkdtemp(path.join(os.tmpdir(), "awsesh-workflow-test-"));
    tempConfigDir = path.join(baseDir, "config");
    tempDataDir = path.join(baseDir, "data");
    tempAwsDir = path.join(baseDir, "aws");
    await fs.mkdir(tempConfigDir, { recursive: true });
    await fs.mkdir(tempDataDir, { recursive: true });
    await fs.mkdir(tempAwsDir, { recursive: true });

    awsesh = createAwsesh({
      configDir: tempConfigDir,
      dataDir: tempDataDir,
      awsDir: tempAwsDir,
    });
    workflowSdk = createAwsesh({ configDir: tempConfigDir, dataDir: tempDataDir, awsDir: tempAwsDir });
    const original = { ...awsesh.sso };
    server = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(request) {
      try {
        const url = new URL(request.url);
        const token = request.headers.get("x-amz-sso_bearer_token") ?? "";
        const sessions = await awsesh.sessions.list();
        const session = sessions.find((session) => session.name === token) ?? sessions[0] ?? sampleSession;
        const accountId = url.searchParams.get("account_id") ?? "";
        const roleName = url.searchParams.get("role_name") ?? "";
        switch (url.pathname) {
          case "/assignment/accounts": {
            if (awsesh.sso.listAccounts === original.listAccounts) break;
            const accounts = await awsesh.sso.listAccounts(session, token);
            return Response.json({ accountList: accounts.map(({ accountId, name }) => ({ accountId, accountName: name })) });
          }
          case "/assignment/roles": {
            if (awsesh.sso.listRoles === original.listRoles) break;
            return Response.json({ roleList: (await awsesh.sso.listRoles(session, token, accountId)).map((roleName) => ({ roleName })) });
          }
          case "/federation/credentials": {
            if (awsesh.sso.getCredentials === original.getCredentials) break;
            const credentials = await awsesh.sso.getCredentials(session, token, accountId, roleName);
            return Response.json({ roleCredentials: { ...credentials, expiration: credentials.expiration.getTime() } });
          }
          case "/client/register":
            return Response.json({ clientId: "private-client-id", clientSecret: "private-client-secret" });
          case "/device_authorization": {
            if (awsesh.sso.startLogin === original.startLogin) break;
            const login = await awsesh.sso.startLogin(session);
            return Response.json({ ...login, expiresIn: Math.ceil((login.expiresAt.getTime() - Date.now()) / 1000) });
          }
          case "/token": {
            if (awsesh.sso.pollForToken === original.pollForToken) break;
            const body = await request.json();
            const login = await awsesh.sso.startLogin(session);
            expect(body).toMatchObject({ deviceCode: login.deviceCode });
            const result = await awsesh.sso.pollForToken(session, login);
            return Response.json(result && { accessToken: result.token, expiresIn: 3600 });
          }
        }
        return Response.json({ message: `Unexpected request: ${url.pathname}` }, { status: 404 });
      } catch (error) {
        return Response.json({ code: "InvalidRequestException", message: error instanceof Error ? error.message : String(error) }, { status: 400 });
      }
    } });
    previousPortal = process.env.AWS_ENDPOINT_URL_SSO;
    previousOidc = process.env.AWS_ENDPOINT_URL_SSO_OIDC;
    process.env.AWS_ENDPOINT_URL_SSO = server.url.href;
    process.env.AWS_ENDPOINT_URL_SSO_OIDC = server.url.href;
  });

  afterEach(async () => {
    server.stop(true);
    if (previousPortal === undefined) delete process.env.AWS_ENDPOINT_URL_SSO;
    else process.env.AWS_ENDPOINT_URL_SSO = previousPortal;
    if (previousOidc === undefined) delete process.env.AWS_ENDPOINT_URL_SSO_OIDC;
    else process.env.AWS_ENDPOINT_URL_SSO_OIDC = previousOidc;
    await fs.rm(path.dirname(tempConfigDir), { recursive: true, force: true });
  });

  function trackingFile() {
    return path.join(tempDataDir, "storage", "credentials", "active.json");
  }

  async function expireProfiles(...names: string[]) {
    const state: { active: ActiveCredential[] } = JSON.parse(await fs.readFile(trackingFile(), "utf8"));
    for (const profile of state.active) {
      if (names.includes(profile.profileName)) profile.expiration = new Date(0).toISOString();
    }
    await fs.writeFile(trackingFile(), JSON.stringify(state));
  }

  const sampleSession: SSOSession = {
    name: "production",
    startUrl: "https://my-org.awsapps.com/start",
    ssoRegion: "us-east-1",
    defaultRegion: "us-east-1",
  };

  const sampleCreds: RoleCredentials = {
    accessKeyId: "AKIAIOSFODNN7EXAMPLE",
    secretAccessKey: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
    sessionToken: "FwoGZXIvYXdzEBYaDH...",
    expiration: new Date(Date.now() + 3600000),
  };

  test("accepts a structural SDK and calls its current method overrides", async () => {
    const accountId = "123456789012";
    const session = { ...sampleSession, name: "memory" };
    const token = { token: "memory-token", startUrl: session.startUrl, expiresAt: sampleCreds.expiration };
    let cache: Awaited<ReturnType<typeof awsesh.accounts.get>>;
    const backend = {
      ...workflowSdk,
      sessions: {
        ...workflowSdk.sessions,
        list: async () => [session],
        get: async (name: string) => name === session.name ? session : undefined,
      },
      tokens: { ...workflowSdk.tokens, get: async () => token },
      accounts: {
        ...workflowSdk.accounts,
        get: async () => cache,
        update: async (_name: string, update: Parameters<typeof workflowSdk.accounts.update>[1]) => {
          cache = await update(cache);
          return cache;
        },
      },
      sso: { ...workflowSdk.sso },
    } satisfies ReturnType<typeof createAwsesh>;
    const workflow = createWorkflow(backend);
    backend.sso.listAccounts = async (value, receivedToken) => {
      expect(value).toEqual(session);
      expect(receivedToken).toBe(token.token);
      return [{ accountId, name: "Custom account", roles: [], rolesLoaded: false }];
    };
    const abort = new AbortController();
    backend.sso.listRoles = async (_session, _token, _account, signal) => {
      expect(signal).toBe(abort.signal);
      return ["ReadOnly"];
    };
    await workflow.refreshAccounts(session.name);
    await workflow.fetchRoles(session, accountId, abort.signal);
    expect(await workflow.snapshot(session.name, true)).toMatchObject({
      sessions: [{ name: session.name, authenticated: true }],
      accountViews: { [session.name]: { accounts: [{ accountId, roles: ["ReadOnly"] }] } },
      accounts: [{ accountId, roles: ["ReadOnly"] }],
    });
    expect(await workflowSdk.accounts.get(session.name)).toBeUndefined();
    const cause = new TypeError("custom transport failure");
    const response = Promise.withResolvers<never>();
    const started = Promise.withResolvers<void>();
    backend.sso.listAccounts = () => { started.resolve(); return response.promise; };
    const pending = [workflow.refreshAccounts(session.name), workflow.refreshAccounts(session.name)]
      .map((refresh) => refresh.catch((error: unknown) => error));
    await started.promise;
    response.reject(cause);
    for (const result of await Promise.all(pending)) expect(result).toBe(cause);
  });

  test("interactive workflow owns account selection and credential lifecycle", async () => {
    const workflow = createWorkflow(workflowSdk);
    await workflow.saveSession(sampleSession, true);
    await awsesh.tokens.save(sampleSession.startUrl, "private-token", new Date(Date.now() + 3600000));
    let requests = 0;
    awsesh.sso.listAccounts = async () => {
      requests++;
      return [{ accountId: "123456789012", name: "Main", roles: [], rolesLoaded: false }];
    };
    let roleRequests = 0;
    awsesh.sso.listRoles = async () => {
      roleRequests++;
      return ["Admin", "ReadOnly"];
    };
    awsesh.sso.getCredentials = async () => sampleCreds;
    await workflow.selectSession("production");
    await workflow.selectSession("production");
    expect(requests).toBe(1);
    await workflow.selectSession("production", true);
    expect(requests).toBe(2);
    await workflow.loadRoles("production", "123456789012");
    await workflow.loadRoles("production", "123456789012");
    expect(roleRequests).toBe(1);
    await workflow.loadRoles("production", "123456789012", true);
    expect(roleRequests).toBe(2);
    expect((await workflow.snapshot("production")).accounts[0].preferredRole).toBeUndefined();
    await workflow.preferRole("production", "123456789012", "ReadOnly");
    await workflow.setRegion("production", "123456789012", "eu-north-1");
    await workflow.setProfile("production", "123456789012", "ReadOnly", "main-readonly");
    expect((await workflow.snapshot("production")).accounts[0].lastProfile).toBeUndefined();
    expect(await awsesh.credentials.listProfiles()).toEqual([]);
    const state = await workflow.assumeRole("production", "123456789012", "ReadOnly");
    expect(state.accounts[0].preferredRole).toBe("ReadOnly");
    expect(state.accounts[0].region).toBe("eu-north-1");
    expect(state.accounts[0].lastProfile).toBe("main-readonly");
    expect(state.credentials[0].profileName).toBe("main-readonly");
    expect(state.lastAccount).toBe("123456789012");
    expect(JSON.stringify(state)).not.toContain("private-token");
    expect(JSON.stringify(state)).not.toContain(sampleCreds.secretAccessKey);
    expect(await awsesh.credentials.listProfiles()).toEqual(["main-readonly"]);
    expect(await workflow.consoleUrl("production", "123456789012", "ReadOnly")).toContain("role_name=ReadOnly");
    await expect(workflow.clearCredential("123456789012", "ReadOnly", "other-profile")).rejects.toThrow("not found");
    const cleared = await workflow.clearCredential("123456789012", "ReadOnly", "main-readonly", "production");
    expect(cleared.credentials).toEqual([]);
    expect(cleared.accounts[0].lastProfile).toBe("main-readonly");
    expect(await awsesh.credentials.listProfiles()).toEqual([]);
    await workflow.assumeRole("production", "123456789012", "ReadOnly");
    await awsesh.setCredential({ credentials: sampleCreds, sessionName: "secondary", accountId: "222222222222", accountName: "Other", roleName: "Admin" });
    await awsesh.credentials.write("unrelated", sampleCreds);
    await expect(workflow.clearAllCredentials("../escape")).rejects.toThrow("not found");
    expect(await awsesh.activeCredentials.list()).toHaveLength(2);
    const clearedAll = await workflow.clearAllCredentials("production");
    expect(clearedAll.credentials).toEqual([]);
    expect(clearedAll.accounts[0].lastProfile).toBe("main-readonly");
    expect(await awsesh.lastProfiles.getAll("secondary")).toEqual({ "222222222222": "default" });
    const restarted = createAwsesh({ configDir: tempConfigDir, dataDir: tempDataDir, awsDir: tempAwsDir });
    expect((await createWorkflow(restarted).snapshot("production")).accounts[0].lastProfile).toBe("main-readonly");
    expect(clearedAll.sessions[0].authenticated).toBe(true);
    expect(await awsesh.lastSetCredential.get()).toBeUndefined();
    expect(await awsesh.credentials.listProfiles()).toEqual(["unrelated"]);
    await awsesh.credentials.removeProfile("unrelated");
    await workflow.assumeRole("production", "123456789012", "ReadOnly");
    const signedOut = await workflow.signOut("production");
    expect(signedOut.credentials).toEqual([]);
    expect(signedOut.sessions[0].authenticated).toBe(false);
    expect(await awsesh.credentials.listProfiles()).toEqual([]);
  });

  test("current selection follows activations and retains the set snapshot through partial expiry, rename and sign-out", async () => {
    const now = Date.now();
    const workflow = createWorkflow(workflowSdk);
    const secondary = { ...sampleSession, name: "secondary", startUrl: "https://secondary.awsapps.com/start" };
    for (const value of [sampleSession, secondary]) {
      await workflow.saveSession(value, true);
      await awsesh.tokens.save(value.startUrl, value.name, new Date(now + 3600000));
    }
    const first = { alias: "primary-admin", sessionName: sampleSession.name, accountId: "123456789012", roleName: "Admin" };
    const second = { alias: "secondary-admin", sessionName: secondary.name, accountId: "234567890123", roleName: "Admin" };
    awsesh.sso.listAccounts = async (value) => {
      const profile = value.name === sampleSession.name ? first : second;
      return [{ accountId: profile.accountId, name: profile.alias, roles: [], rolesLoaded: false }];
    };
    awsesh.sso.listRoles = async () => ["Admin"];
    awsesh.sso.getCredentials = async () => sampleCreds;
    await workflow.selectSession(first.sessionName);
    await workflow.loadRoles(first.sessionName, first.accountId);
    await workflow.assumeRole(first.sessionName, first.accountId, first.roleName);
    const single = await awsesh.currentSelection.get();
    expect(single).toMatchObject({ kind: "single", credential: { profileName: "default" } });
    await expireProfiles("default");
    expect(await awsesh.currentSelection.get()).toBeUndefined();

    await awsesh.profileGroups.save("team", [first, second]);
    await awsesh.profileGroups.save("primary", [first]);
    awsesh.sso.getCredentials = async (_, __, accountId) => ({
      ...sampleCreds, expiration: new Date(now + (accountId === first.accountId ? 10000 : 3600000)),
    });
    expect((await workflow.assumeAccessSet("team")).map(({ profileName }) => profileName)).toEqual([first.alias, second.alias]);
    expect(await awsesh.lastSetCredential.get()).toBeUndefined();
    await workflow.clearCredential(second.accountId, second.roleName, second.alias);
    expect(await awsesh.currentSelection.get()).toMatchObject({
      kind: "access-set", name: "team", profiles: [{ profileName: first.alias }, { profileName: second.alias }],
      activeProfiles: [{ profileName: first.alias }],
    });
    await workflow.assumeAccessSet("primary");
    expect(await awsesh.currentSelection.get()).toMatchObject({
      kind: "access-set", name: "primary", activeProfiles: [{ profileName: first.alias }],
    });
    await workflow.assumeRole(first.sessionName, first.accountId, first.roleName);
    expect((await awsesh.currentSelection.get())?.kind).toBe("single");
    await awsesh.clearCredential(first.accountId, first.roleName, "default");
    expect(await awsesh.currentSelection.get()).toBeUndefined();

    await awsesh.setCredential({
      credentials: sampleCreds, sessionName: first.sessionName, accountId: first.accountId,
      accountName: "Primary", roleName: "ReadOnly",
    });
    const profiles = await workflow.assumeAccessSet("team");
    await awsesh.profileGroups.remove("team");
    const restarted = createAwsesh({ configDir: tempConfigDir, dataDir: tempDataDir, awsDir: tempAwsDir });
    await expireProfiles(first.alias);
    {
      expect(await restarted.currentSelection.get()).toMatchObject({
        kind: "access-set", name: "team", profiles, activeProfiles: [profiles[1]],
      });
      const partial = await fs.readFile(trackingFile());
      await expireProfiles(second.alias);
      expect(await restarted.currentSelection.get()).toBeUndefined();
      await fs.writeFile(trackingFile(), partial);
      await awsesh.clearCredential(first.accountId, first.roleName, first.alias);
      await awsesh.activeCredentials.save({ ...profiles[0], expiration: sampleCreds.expiration.toISOString() });
      expect(await restarted.currentSelection.get()).toMatchObject({ activeProfiles: [profiles[1]] });

      await workflow.saveSession({ ...secondary, name: "renamed" }, false, secondary.name);
      expect(await restarted.currentSelection.get()).toMatchObject({
        profiles, activeProfiles: [{ ...profiles[1], sessionName: "renamed" }],
      });
      await workflow.signOut("renamed");
      expect(await restarted.currentSelection.get()).toBeUndefined();
      expect((await restarted.activeCredentials.list()).some(({ profileName }) => profileName === "default")).toBe(true);
      await workflow.clearAllCredentials();
      expect(await restarted.currentSelection.get()).toBeUndefined();
      expect(await restarted.activeCredentials.list()).toEqual([]);
    }
  });

  test("renewing an access-set profile preserves its alias, region and current selection", async () => {
    const workflow = createWorkflow(workflowSdk);
    const name = sampleSession.name;
    const member = { alias: "team-admin", sessionName: name, accountId: "123456789012", roleName: "Admin" };
    const other = { ...member, alias: "team-reader", accountId: "234567890123", roleName: "ReadOnly" };
    await workflow.saveSession(sampleSession, true);
    await awsesh.tokens.save(sampleSession.startUrl, "mock-token", new Date(Date.now() + 3600000));
    awsesh.sso.listAccounts = async () => [member, other].map(({ accountId, alias }) =>
      ({ accountId, name: alias, roles: [], rolesLoaded: false }));
    awsesh.sso.listRoles = async () => ["Admin", "ReadOnly"];
    awsesh.sso.getCredentials = async () => sampleCreds;
    await awsesh.profileGroups.save("team", [member, other]);
    await workflow.assumeAccessSet("team");
    const original = await awsesh.currentSelection.get();
    const file = path.join(tempAwsDir, "credentials");
    const before = await fs.readFile(file, "utf8");
    await workflow.setRegion(name, member.accountId, "eu-north-1");
    await workflow.setProfile(name, member.accountId, member.roleName, "different-profile");

    const expiration = new Date(Date.now() + 7200000);
    awsesh.sso.getCredentials = async (_, __, accountId, roleName) => {
      expect([accountId, roleName]).toEqual([member.accountId, member.roleName]);
      return { ...sampleCreds, sessionToken: "renewed-token", expiration };
    };
    const renew = () => workflow.renewCredential(name, member.accountId, member.roleName, member.alias);
    const result = await renew();
    expect(await fs.readFile(file, "utf8")).toBe(before.replace(sampleCreds.sessionToken, "renewed-token"));
    expect(await awsesh.currentSelection.get()).toMatchObject({
      ...original,
      activeProfiles: [
        { profileName: member.alias, region: sampleSession.defaultRegion, expiration: expiration.toISOString() },
        { profileName: other.alias, expiration: sampleCreds.expiration.toISOString() },
      ],
    });
    expect(JSON.stringify(result)).not.toContain("renewed-token");

    const started = Promise.withResolvers<void>();
    const finish = Promise.withResolvers<RoleCredentials>();
    awsesh.sso.getCredentials = () => { started.resolve(); return finish.promise; };
    const pending = renew();
    await started.promise;
    await workflow.clearCredential(member.accountId, member.roleName, member.alias, name);
    finish.resolve({ ...sampleCreds, expiration });
    await expect(pending).rejects.toThrow("changed during renewal");
    expect(await awsesh.credentials.listProfiles()).toEqual([other.alias]);
    await awsesh.tokens.remove(sampleSession.startUrl);
    await expect(renew()).rejects.toThrow("Sign in");
  });

  test("failed set and single activations roll back credentials and preserve the current selection", async () => {
    const workflow = createWorkflow(workflowSdk);
    const accountId = "123456789012";
    const roleName = "Admin";
    const sessionName = sampleSession.name;
    await workflow.saveSession(sampleSession, true);
    await awsesh.tokens.save(sampleSession.startUrl, "mock-token", new Date(Date.now() + 3600000));
    awsesh.sso.listAccounts = async () => [{ accountId, name: "Main", roles: [], rolesLoaded: false }];
    awsesh.sso.listRoles = async () => [roleName];
    awsesh.sso.getCredentials = async () => sampleCreds;
    await workflow.selectSession(sessionName);
    await workflow.loadRoles(sessionName, accountId);
    await workflow.assumeRole(sessionName, accountId, roleName);
    await awsesh.profileGroups.save("team", [{ alias: "team-admin", sessionName, accountId, roleName }]);
    const file = path.join(tempAwsDir, "credentials");
    const previousFile = await fs.readFile(file, "utf8");
    const previous = await awsesh.currentSelection.get();
    awsesh.sso.getCredentials = async () => { throw new Error("Credential request failed"); };
    await expect(workflow.assumeAccessSet("team")).rejects.toThrow("Credential request failed");
    expect(await awsesh.currentSelection.get()).toEqual(previous);
    expect(await fs.readFile(file, "utf8")).toBe(previousFile);

    awsesh.sso.getCredentials = async () => sampleCreds;
    let resolutions = 0;
    const switching = createAwsesh({
      configDir: tempConfigDir, dataDir: tempDataDir, awsDir: tempAwsDir,
      resolveAwsDir: async () => ++resolutions === 1 ? tempAwsDir : path.join(tempAwsDir, "switched"),
    });
    await expect(createWorkflow(switching).assumeAccessSet("team")).rejects.toThrow("directory changed");
    await expect(Credentials.writeProfiles(tempAwsDir, [{
      profileName: "team-admin", credentials: sampleCreds,
    }], async () => { throw new Error("Credential tracking unavailable"); }))
      .rejects.toThrow("Credential tracking unavailable");
    expect(await awsesh.currentSelection.get()).toEqual(previous);
    expect(await fs.readFile(file, "utf8")).toBe(previousFile);

    await workflow.assumeAccessSet("team");
    const activeSet = await awsesh.currentSelection.get();
    const setFile = await fs.readFile(file, "utf8");
    const profiles = await awsesh.lastProfiles.getAll(sessionName);
    const selected = await awsesh.lastSelected.get();
    await expect(awsesh.setCredential({
      credentials: { ...sampleCreds, accessKeyId: "replacement" },
      sessionName, accountId, accountName: "Replacement", roleName, profileName: "other",
    }, {
      rememberAccount: false, validate: async () => { await fs.appendFile(trackingFile(), "\n"); },
    })).rejects.toThrow("changed");
    expect(await awsesh.currentSelection.get()).toEqual(activeSet);
    expect(await fs.readFile(file, "utf8")).toBe(setFile);
    expect(await awsesh.lastProfiles.getAll(sessionName)).toEqual(profiles);
    expect(await awsesh.lastSelected.get()).toEqual(selected);
  });

  test("account revalidation replaces the cached list without discarding roles or clearing it on failure", async () => {
    const workflow = createWorkflow(workflowSdk);
    const name = sampleSession.name;
    const retained = { accountId: "111", name: "Old name", roles: ["ReadOnly"], rolesLoaded: true };
    const removed = { accountId: "222", name: "Removed", roles: [], rolesLoaded: false };
    const added = { accountId: "333", name: "Added", roles: [], rolesLoaded: false };
    const response = Promise.withResolvers<Awaited<ReturnType<typeof awsesh.sso.listAccounts>>>();
    await workflow.saveSession(sampleSession, true);
    await awsesh.tokens.save(sampleSession.startUrl, "mock-token", new Date(Date.now() + 3600000));
    await awsesh.accounts.save(name, { accounts: [retained, removed], lastUpdated: 0 });
    let requests = 0;
    const started = Promise.withResolvers<void>();
    awsesh.sso.listAccounts = () => {
      requests++;
      started.resolve();
      return response.promise;
    };

    const cached = await workflow.selectCachedSession(name);
    expect(cached.accounts.map((account) => account.name)).toEqual(["Old name", "Removed"]);
    expect(cached.accounts[0]).toMatchObject({ roles: [], rolesLoaded: false });

    const refresh = workflow.refreshAccounts(name);
    await started.promise;
    const manualRefresh = workflow.refreshAccounts(name);
    awsesh.sso.listRoles = async () => ["Admin"];
    await workflow.loadRoles(name, retained.accountId);
    expect((await awsesh.accounts.get(name))?.lastUpdated).toBe(0);
    expect((await workflow.snapshot(name)).accounts).toHaveLength(2);
    response.resolve([{ ...retained, name: "Renamed", roles: [], rolesLoaded: false }, added]);
    await Promise.all([refresh, manualRefresh]);
    expect(requests).toBe(1);
    const refreshed = await workflow.snapshot(name);
    expect(refreshed.accounts).toMatchObject([added, { ...retained, name: "Renamed", roles: ["Admin"] }]);
    expect(await awsesh.accounts.get(name)).toMatchObject({ accounts: refreshed.accounts.map(({ accountId }) => ({ accountId })) });

    awsesh.sso.listAccounts = async () => { throw new Error("Service unavailable"); };
    await expect(workflow.refreshAccounts(name)).rejects.toThrow("Service unavailable");
    expect((await workflow.snapshot(name)).accounts).toEqual(refreshed.accounts);
  });

  test("a new sign-in refreshes independently and reloads roles for the same account", async () => {
    const workflow = createWorkflow(workflowSdk);
    const name = sampleSession.name;
    const account = { accountId: "111", name: "Account", roles: [], rolesLoaded: false };
    const expiresAt = new Date(Date.now() + 3600000);
    await workflow.saveSession(sampleSession, true);
    await awsesh.tokens.save(sampleSession.startUrl, "admin-token", expiresAt);
    awsesh.sso.listAccounts = async () => [account];
    awsesh.sso.listRoles = async () => ["AdministratorAccess"];
    await workflow.refreshAccounts(name);
    expect((await workflow.loadRoles(name, account.accountId)).accounts[0].roles).toEqual(["AdministratorAccess"]);

    const rolesStarted = Promise.withResolvers<void>();
    const obsoleteRoles = Promise.withResolvers<string[]>();
    awsesh.sso.listRoles = () => {
      rolesStarted.resolve();
      return obsoleteRoles.promise;
    };
    const staleRoles = workflow.loadRoles(name, account.accountId, true).catch((error: unknown) => error);
    await rolesStarted.promise;
    const started = Promise.withResolvers<void>();
    const obsolete = Promise.withResolvers<typeof account[]>();
    awsesh.sso.listAccounts = async (_session, token) => {
      if (token === "readonly-token") return [account];
      started.resolve();
      return obsolete.promise;
    };
    const staleResult = workflow.refreshAccounts(name).catch((error: unknown) => error);
    await started.promise;
    await workflow.signOut(name);
    await awsesh.tokens.save(sampleSession.startUrl, "readonly-token", expiresAt);

    expect((await workflow.selectCachedSession(name)).accounts[0]).toMatchObject(account);
    expect((await workflow.refreshAccounts(name)).accounts).toEqual([account]);
    awsesh.sso.listRoles = async (_session, token) => {
      expect(token).toBe("readonly-token");
      return ["ReadOnlyAccess"];
    };
    expect((await workflow.loadRoles(name, account.accountId)).accounts[0].roles).toEqual(["ReadOnlyAccess"]);
    obsolete.resolve([]);
    obsoleteRoles.resolve(["AdministratorAccess"]);
    expect(await staleResult).toMatchObject({ name: "Error", message: "SSO session changed during refresh" });
    expect(await staleRoles).toMatchObject({ name: "Error", message: "SSO session changed during refresh" });
    expect((await workflow.snapshot(name)).accounts[0].roles).toEqual(["ReadOnlyAccess"]);
  });

  test("interactive workflow validates session and preference inputs before writing", async () => {
    const workflow = createWorkflow(workflowSdk);
    await expect(workflow.saveSession({ ...sampleSession, startUrl: "invalid" })).rejects.toBeInstanceOf(TypeError);
    await expect(workflow.saveSession({ ...sampleSession, name: "   " })).rejects.toThrow("required");
    await expect(workflow.saveSession({ ...sampleSession, startUrl: "http://example.com" })).rejects.toThrow("HTTPS");
    await expect(workflow.saveSession({ ...sampleSession, ssoRegion: "invalid" })).rejects.toThrow("region");
    expect(await awsesh.sessions.count()).toBe(0);
    await workflow.saveSession(sampleSession, true);
    await expect(workflow.saveSession(sampleSession, true)).rejects.toThrow("already exists");
    await awsesh.accounts.save(sampleSession.name, {
      accounts: [{ accountId: "123", name: "Main", roles: ["Admin"], rolesLoaded: true }],
      lastUpdated: Date.now(),
    });
    await expect(workflow.setRegion("production", "123", "region\ninjection")).rejects.toThrow("region");
    await expect(workflow.preferRole("production", "123", "Unknown")).rejects.toThrow("not available");
    await expect(workflow.assumeRole("production", "123", "Admin")).rejects.toThrow("Sign in");
    await awsesh.tokens.save(sampleSession.startUrl, "mock-token", new Date(Date.now() + 3600000));
    awsesh.sso.listRoles = async () => ["Admin"];
    await workflow.loadRoles("production", "123");
    await expect(workflow.setProfile("production", "123", "Admin", "profile\n[default]")).rejects.toThrow("profile");
    await expect(workflow.snapshot("../escape")).rejects.toThrow("not found");
    const removed = await workflow.removeSession("production");
    expect(removed.sessions).toEqual([]);
  });

  test("session and account names survive credential and profile operations", async () => {
    const workflow = createWorkflow(workflowSdk);
    awsesh.sso.listRoles = async () => ["AdministratorAccess"];
    awsesh.sso.getCredentials = async () => sampleCreds;
    await awsesh.tokens.save(sampleSession.startUrl, "mock-token", new Date(Date.now() + 3600000));
    for (const [name, accountName] of [["Lantmännen", "Production / [東京]"], ["__proto__", "constructor"], ["constructor", "__proto__"]]) {
      const account = { accountId: "123456789012", name: accountName, roles: [], rolesLoaded: false };
      awsesh.sso.listAccounts = async () => [account];
      await workflow.saveSession({ ...sampleSession, name }, true);
      expect((await workflow.selectSession(name)).accounts[0].name).toBe(accountName);
      await workflow.loadRoles(name, account.accountId);
      await workflow.setProfile(name, account.accountId, "AdministratorAccess", "account-admin");
      const state = await workflow.assumeRole(name, account.accountId, "AdministratorAccess");
      expect(state.credentials[0]).toMatchObject({ sessionName: name, accountName, profileName: "account-admin" });
      await workflow.setProfile(name, account.accountId, "AdministratorAccess", "");
      expect(await awsesh.profileNames.get(name, accountName, "AdministratorAccess")).toBeUndefined();
      await workflow.clearAllCredentials(name);
      await workflow.removeSession(name);
    }
    expect(await awsesh.sessions.list()).toEqual([]);
  });

  test("renaming from either client preserves all session state and rejects collisions", async () => {
    const workflow = createWorkflow(workflowSdk);
    await fs.mkdir(path.join(tempConfigDir, "sessions"), { recursive: true });
    await fs.writeFile(path.join(tempConfigDir, "sessions", "Lantmännen.json"), JSON.stringify({ ...sampleSession, name: "Lantmännen" }));
    await fs.mkdir(path.join(tempDataDir, "storage", "accounts"), { recursive: true });
    await fs.writeFile(path.join(tempDataDir, "storage", "accounts", "Lantmännen.json"), JSON.stringify({
      accounts: [{ accountId: "123456789012", name: "Account / [Production]", roles: ["Admin"], rolesLoaded: true }], lastUpdated: Date.now(),
    }));
    await workflow.saveSession({ ...sampleSession, name: "lantmännen" }, true);
    expect((await workflow.snapshot("lantmännen")).accounts).toEqual([]);
    await workflow.removeSession("lantmännen");
    await workflow.saveSession({ ...sampleSession, name: "Other" }, true);
    await awsesh.tokens.save(sampleSession.startUrl, "mock-token", new Date(Date.now() + 3600000));
    awsesh.sso.listAccounts = async () => { throw new Error("Renaming must preserve the existing account cache"); };
    awsesh.sso.listRoles = async () => ["Admin"];
    awsesh.sso.getCredentials = async () => sampleCreds;
    await workflow.selectSession("Lantmännen");
    await workflow.loadRoles("Lantmännen", "123456789012");
    await workflow.preferRole("Lantmännen", "123456789012", "Admin");
    await workflow.setRegion("Lantmännen", "123456789012", "eu-north-1");
    await workflow.setProfile("Lantmännen", "123456789012", "Admin", "production-admin");
    await workflow.pinAccount("Lantmännen", "123456789012", true);
    await workflow.setAccountGroup("Lantmännen", "123456789012", "Production");
    await workflow.collapseAccountGroup("Lantmännen", "Production", true);
    await workflow.assumeRole("Lantmännen", "123456789012", "Admin");
    const initial = await workflow.snapshot("Lantmännen");
    await expect(workflow.saveSession({ ...sampleSession, name: "Other" }, false, "Lantmännen")).rejects.toThrow("already exists");
    expect(await workflow.snapshot("Lantmännen")).toEqual(initial);
    let original = "Lantmännen";
    for (const [index, name] of ["lantmännen", "__proto__"].entries()) {
      if (index % 2 === 0) await workflow.saveSession({ ...sampleSession, name }, false, original);
      if (index % 2 !== 0) await awsesh.sessions.save({ ...sampleSession, name }, original);
      expect(await awsesh.sessions.get(original)).toBeUndefined();
      const restarted = createAwsesh({ configDir: tempConfigDir, dataDir: tempDataDir, awsDir: tempAwsDir });
      const state = await createWorkflow(restarted).snapshot(name);
      expect(state.accounts).toEqual(initial.accounts);
      expect(state.collapsedGroups).toEqual(initial.collapsedGroups);
      expect(state.lastAccount).toBe(initial.lastAccount);
      expect(state.lastSession).toBe(name);
      expect(state.lastSelected.session).toBe(name);
      expect(state.credentials[0].sessionName).toBe(name);
      expect((await restarted.lastSetCredential.get())?.sessionName).toBe(name);
      expect(state.sessions.find((value) => value.name === name)?.authenticated).toBe(true);
      expect(await restarted.credentials.listProfiles()).toEqual(["production-admin"]);
      original = name;
    }
    expect(await awsesh.sessions.count()).toBe(2);
    await workflow.signOut(original);
    expect(await awsesh.credentials.listProfiles()).toEqual([]);
  });

  test("interactive workflow arranges accounts per session", async () => {
    const workflow = createWorkflow(workflowSdk);
    await workflow.saveSession(sampleSession, true);
    await workflow.saveSession({ ...sampleSession, name: "secondary" }, true);
    await awsesh.accounts.save(sampleSession.name, {
      accounts: [
        { accountId: "111", name: "Payments prod", roles: [], rolesLoaded: false },
        { accountId: "222", name: "Payments dev", roles: [], rolesLoaded: false },
        { accountId: "333", name: "Sandbox", roles: [], rolesLoaded: false },
      ],
      lastUpdated: Date.now(),
    });
    const empty = await workflow.snapshot("production");
    expect(empty.accounts.map((value) => [value.pinned, value.group])).toEqual([[false, undefined], [false, undefined], [false, undefined]]);
    expect(empty.collapsedGroups).toEqual([]);

    await workflow.pinAccount("production", "333", true);
    await workflow.pinAccount("production", "333", true);
    await workflow.setAccountGroup("production", "111", "Production");
    await workflow.setAccountGroup("production", "222", "Development");
    await workflow.collapseAccountGroup("production", "Development", true);
    await workflow.collapseAccountGroup("production", "", true);
    let state = await workflow.snapshot("production");
    expect(state.accounts.map((value) => [value.accountId, value.pinned, value.group])).toEqual([
      ["111", false, "Production"],
      ["222", false, "Development"],
      ["333", true, undefined],
    ]);
    expect(state.collapsedGroups).toEqual(["Development", ""]);
    expect((await awsesh.accountLayout.get("production")).pinned).toEqual(["333"]);
    expect((await workflow.snapshot("secondary")).collapsedGroups).toEqual([]);
    await awsesh.accountLayout.update("production", (layout) => ({ ...layout, favoritesCollapsed: true }));

    state = await workflow.renameAccountGroup("production", "Development", "Production");
    expect(state.accounts.filter((value) => value.group === "Production").map((value) => value.accountId)).toEqual(["111", "222"]);
    expect(state.collapsedGroups).toEqual(["Production", ""]);
    state = await workflow.setAccountGroup("production", "222", "");
    expect(state.accounts[1].group).toBeUndefined();
    state = await workflow.removeAccountGroup("production", "Production");
    expect(state.accounts.every((value) => value.group === undefined)).toBe(true);
    expect(state.collapsedGroups).toEqual([""]);
    state = await workflow.pinAccount("production", "333", false);
    expect(state.accounts[2].pinned).toBe(false);
    expect((await awsesh.accountLayout.get("production")).favoritesCollapsed).toBe(true);
    expect((await awsesh.accountLayout.get("secondary")).favoritesCollapsed).toBeUndefined();

    await expect(workflow.pinAccount("production", "999", true)).rejects.toThrow("Account not found");
    await expect(workflow.setAccountGroup("production", "111", " Padded ")).rejects.toThrow("Group names");
    await expect(workflow.setAccountGroup("production", "111", "Line\nbreak")).rejects.toThrow("Group names");
    await expect(workflow.setAccountGroup("production", "111", "x".repeat(65))).rejects.toThrow("Group names");
    await expect(workflow.renameAccountGroup("production", "Production", "")).rejects.toThrow("Group names");
    await expect(workflow.collapseAccountGroup("../escape", "", true)).rejects.toThrow("not found");
  });

  test("interactive workflow keeps device authorization inside the SDK", async () => {
    const workflow = createWorkflow(workflowSdk);
    await workflow.saveSession(sampleSession);
    awsesh.sso.startLogin = async () => ({
      verificationUri: "https://example.com/verify",
      verificationUriComplete: "https://example.com/verify?code=ABC",
      userCode: "ABC", deviceCode: "private-device-code", interval: 0,
      clientId: "private-client-id", clientSecret: "private-client-secret",
      expiresAt: new Date(Date.now() + 60000), startUrl: sampleSession.startUrl,
    });
    awsesh.sso.pollForToken = async () => ({ token: "private-token", expiresAt: new Date(Date.now() + 3600000) });
    expect(await workflow.startLogin("production")).toEqual({ url: "https://example.com/verify?code=ABC", code: "ABC" });
    await workflow.saveSession({ ...sampleSession, name: "Lantmännen / renamed" }, false, "production");
    expect(await workflow.pollLogin("Lantmännen / renamed")).toEqual({ complete: true });
    await workflow.saveSession(sampleSession, false, "Lantmännen / renamed");
    expect((await workflow.snapshot()).sessions[0].authenticated).toBe(true);
    await workflow.startLogin("production");
    await workflow.cancelLogin("production");
    await expect(workflow.pollLogin("production")).rejects.toThrow("Start a new");
    awsesh.sso.startLogin = async () => ({
      verificationUri: "https://example.com", verificationUriComplete: "https://example.com",
      userCode: "ABC", deviceCode: "private", interval: 1, clientId: "private", clientSecret: "private",
      expiresAt: new Date(Date.now() - 1000), startUrl: sampleSession.startUrl,
    });
    await workflow.startLogin("production");
    await expect(workflow.pollLogin("production")).rejects.toThrow("expired");
  });

  test("complete credential lifecycle", async () => {
    // 1. Create session
    await awsesh.sessions.save(sampleSession);
    expect(await awsesh.sessions.exists("production")).toBe(true);

    // 2. Save token
    const expiresAt = new Date(Date.now() + 3600000);
    await awsesh.tokens.save(sampleSession.startUrl, "test-token", expiresAt);
    const token = await awsesh.tokens.get(sampleSession.startUrl);
    expect(token).toBeDefined();
    expect(token?.token).toBe("test-token");

    // 3. Cache accounts
    await awsesh.accounts.save("production", {
      accounts: [
        { accountId: "123456789012", name: "Main", roles: ["AdministratorAccess"], rolesLoaded: true },
        { accountId: "111222333444", name: "Dev", roles: ["Developer"], rolesLoaded: true },
      ],
      lastUpdated: Date.now(),
    });
    const cached = await awsesh.accounts.get("production");
    expect(cached?.accounts).toHaveLength(2);

    // 4. Set credential for Main account
    const result = await awsesh.setCredential({
      credentials: sampleCreds,
      sessionName: "production",
      accountId: "123456789012",
      accountName: "Main",
      roleName: "AdministratorAccess",
      region: "us-east-1",
    });

    expect(result.profileName).toBe("default");
    expect(result.isDefault).toBe(true);

    // 5. Verify credential tracking
    const active = await awsesh.activeCredentials.list();
    expect(active).toHaveLength(1);
    expect(active[0].accountId).toBe("123456789012");
    expect(active[0].sessionName).toBe("production");

    // 6. Verify last-set credential
    const lastSet = await awsesh.lastSetCredential.get();
    expect(lastSet).toBeDefined();
    expect(lastSet?.accountId).toBe("123456789012");
    expect(lastSet?.roleName).toBe("AdministratorAccess");

    // 7. Verify last-selected
    const lastSelected = await awsesh.lastSelected.get();
    expect(lastSelected).toEqual({
      session: "production",
      account: "Main",
      role: "AdministratorAccess",
    });

    // 8. Verify last-session
    await awsesh.lastSession.save("production");
    expect(await awsesh.lastSession.get()).toBe("production");

    // 9. Set credential for Dev account with custom profile
    const devResult = await awsesh.setCredential({
      credentials: { ...sampleCreds, accessKeyId: "DEV_KEY" },
      sessionName: "production",
      accountId: "111222333444",
      accountName: "Dev",
      roleName: "Developer",
      profileName: "dev-profile",
      region: "eu-west-1",
    });
    expect(devResult.profileName).toBe("dev-profile");
    expect(devResult.isDefault).toBe(false);

    // 10. Verify both credentials are active
    const activeAfterTwo = await awsesh.activeCredentials.list();
    expect(activeAfterTwo).toHaveLength(2);

    // 11. Clear Dev credential
    await awsesh.clearCredential("111222333444", "Developer", "dev-profile");
    const activeAfterClear = await awsesh.activeCredentials.list();
    expect(activeAfterClear).toHaveLength(1);
    expect(activeAfterClear[0].accountId).toBe("123456789012");

    // 12. Clear all credentials
    await awsesh.clearAllCredentials(true);
    const activeAfterAllClear = await awsesh.activeCredentials.list();
    expect(activeAfterAllClear).toEqual([]);

    // 13. Verify last-set is cleared
    const lastSetAfterClear = await awsesh.lastSetCredential.get();
    expect(lastSetAfterClear).toBeUndefined();

    // 14. Verify profiles are removed
    const profiles = await awsesh.credentials.listProfiles();
    expect(profiles).toEqual([]);
  });

  test("session CRUD workflow", async () => {
    // Create sessions
    await awsesh.sessions.save({
      name: "dev",
      startUrl: "https://dev.awsapps.com/start",
      ssoRegion: "us-east-1",
      defaultRegion: "us-east-1",
    });
    await awsesh.sessions.save({
      name: "staging",
      startUrl: "https://staging.awsapps.com/start",
      ssoRegion: "eu-west-1",
      defaultRegion: "eu-west-1",
    });
    await awsesh.sessions.save({
      name: "prod",
      startUrl: "https://prod.awsapps.com/start",
      ssoRegion: "us-west-2",
      defaultRegion: "us-west-2",
    });

    expect(await awsesh.sessions.count()).toBe(3);

    // List sessions
    const sessions = await awsesh.sessions.list();
    expect(sessions).toHaveLength(3);

    // Load a specific session
    const staging = await awsesh.sessions.get("staging");
    expect(staging?.ssoRegion).toBe("eu-west-1");

    // Update a session
    await awsesh.sessions.save({
      name: "staging",
      startUrl: "https://new-staging.awsapps.com/start",
      ssoRegion: "eu-west-1",
      defaultRegion: "eu-central-1",
    });
    const updated = await awsesh.sessions.get("staging");
    expect(updated?.defaultRegion).toBe("eu-central-1");

    // Delete a session
    await awsesh.sessions.remove("dev");
    expect(await awsesh.sessions.count()).toBe(2);
    expect(await awsesh.sessions.exists("dev")).toBe(false);
  });

  test("token management workflow", async () => {
    const startUrl = "https://test.awsapps.com/start";

    // Save and retrieve token
    await awsesh.tokens.save(startUrl, "fresh-token", new Date(Date.now() + 3600000));
    const valid = await awsesh.tokens.get(startUrl);
    expect(valid).toBeDefined();
    expect(awsesh.tokens.isValid(valid!)).toBe(true);

    // Expired token is not returned by get()
    await awsesh.tokens.save(startUrl, "expired-token", new Date(Date.now() - 3600000));
    const expired = await awsesh.tokens.get(startUrl);
    expect(expired).toBeUndefined();

    // But getWithExpired returns it
    const expiredWith = await awsesh.tokens.getWithExpired(startUrl);
    expect(expiredWith).toBeDefined();
    expect(expiredWith?.token).toBe("expired-token");
    expect(awsesh.tokens.isValid(expiredWith!)).toBe(false);

    // Remove token
    await awsesh.tokens.remove(startUrl);
    const afterRemove = await awsesh.tokens.get(startUrl);
    expect(afterRemove).toBeUndefined();
  });

  test("preference tracking workflow", async () => {
    const sessionName = "production";

    // Preferred roles
    await awsesh.preferredRoles.save(sessionName, "123", "Admin");
    await awsesh.preferredRoles.save(sessionName, "456", "ReadOnly");
    expect(await awsesh.preferredRoles.get(sessionName, "123")).toBe("Admin");
    expect(await awsesh.preferredRoles.getAll(sessionName)).toEqual({
      "123": "Admin",
      "456": "ReadOnly",
    });

    // Preferred regions
    await awsesh.preferredRegions.save(sessionName, "123", "us-east-1");
    await awsesh.preferredRegions.save(sessionName, "456", "eu-west-1");
    expect(await awsesh.preferredRegions.get(sessionName, "123")).toBe("us-east-1");

    // Profile names
    await awsesh.profileNames.save(sessionName, "Main", "Admin", "main-admin");
    await awsesh.profileNames.save(sessionName, "Main", "ReadOnly", "main-ro");
    expect(await awsesh.profileNames.get(sessionName, "Main", "Admin")).toBe("main-admin");
    expect(await awsesh.profileNames.getForAccount(sessionName, "Main")).toEqual({
      Admin: "main-admin",
      ReadOnly: "main-ro",
    });

    // Remove profile name
    await awsesh.profileNames.remove(sessionName, "Main", "Admin");
    expect(await awsesh.profileNames.get(sessionName, "Main", "Admin")).toBeUndefined();
    expect(await awsesh.profileNames.getForAccount(sessionName, "Main")).toEqual({
      ReadOnly: "main-ro",
    });
  });

  test("clearSessionCredentials clears all session data", async () => {
    // Set up credentials for two sessions
    await awsesh.setCredential({
      credentials: sampleCreds,
      sessionName: "session-a",
      accountId: "111",
      accountName: "Account1",
      roleName: "Admin",
      profileName: "profile-a",
    });
    await awsesh.setCredential({
      credentials: sampleCreds,
      sessionName: "session-a",
      accountId: "222",
      accountName: "Account2",
      roleName: "Admin",
      profileName: "profile-b",
    });
    await awsesh.setCredential({
      credentials: sampleCreds,
      sessionName: "session-b",
      accountId: "333",
      accountName: "Account3",
      roleName: "Admin",
      profileName: "profile-c",
    });

    // Clear session-a credentials
    await awsesh.clearSessionCredentials("session-a", true);

    const active = await awsesh.activeCredentials.list();
    expect(active).toHaveLength(1);
    expect(active[0].sessionName).toBe("session-b");

    const profiles = await awsesh.credentials.listProfiles();
    expect(profiles).toContain("profile-c");
    expect(profiles).not.toContain("profile-a");
    expect(profiles).not.toContain("profile-b");
  });
});
