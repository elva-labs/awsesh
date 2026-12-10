import { describe, expect, test } from "bun:test";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { AWSClient } from "../src/client";

describe("AWSClient", () => {
  describe("getDashboardURL", () => {
    test("returns dashboard URL from start URL", () => {
      const client = new AWSClient("us-east-1");
      const result = client.getDashboardURL("https://my-sso.awsapps.com/start");
      expect(result).toBe("https://my-sso.awsapps.com/start/#/?tab=accounts");
    });

    test("handles start URL with trailing slash", () => {
      const client = new AWSClient("us-east-1");
      const result = client.getDashboardURL("https://my-sso.awsapps.com/start/");
      expect(result).toBe("https://my-sso.awsapps.com/start/#/?tab=accounts");
    });
  });

  describe("getAccountURL", () => {
    test("returns console URL with account and role", () => {
      const client = new AWSClient("us-east-1");
      const result = client.getAccountURL(
        "123456789012",
        "https://my-sso.awsapps.com/start",
        "AdministratorAccess"
      );
      expect(result).toBe(
        "https://my-sso.awsapps.com/start/#/console?account_id=123456789012&role_name=AdministratorAccess"
      );
    });

    test("handles start URL with trailing slash", () => {
      const client = new AWSClient("us-east-1");
      const result = client.getAccountURL(
        "123456789012",
        "https://my-sso.awsapps.com/start/",
        "Admin"
      );
      expect(result).toBe(
        "https://my-sso.awsapps.com/start/#/console?account_id=123456789012&role_name=Admin"
      );
    });
  });

  describe("getRegion", () => {
    test("returns the region passed to constructor", () => {
      const client = new AWSClient("eu-west-1");
      expect(client.getRegion()).toBe("eu-west-1");
    });
  });

  test("aborts an in-flight role page through the native transport", async () => {
    const requested = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    let pages = 0;
    const server = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(request) {
      pages++;
      const url = new URL(request.url);
      if (!url.searchParams.has("next_token")) {
        return Response.json({ roleList: [{ roleName: "ReadOnly" }], nextToken: "second" });
      }
      requested.resolve();
      await release.promise;
      return Response.json({ roleList: [{ roleName: "Admin" }], nextToken: "unexpected" });
    } });
    const previous = process.env.AWS_ENDPOINT_URL_SSO;
    process.env.AWS_ENDPOINT_URL_SSO = server.url.href;
    try {
      const abort = new AbortController();
      const pending = new AWSClient("us-east-1").listAccountRoles("synthetic-token", "123456789012", abort.signal);
      await requested.promise;
      abort.abort();
      await expect(pending).rejects.toMatchObject({ name: "AbortError" });
      expect(pages).toBe(2);
    } finally {
      release.resolve();
      server.stop(true);
      if (previous === undefined) delete process.env.AWS_ENDPOINT_URL_SSO;
      else process.env.AWS_ENDPOINT_URL_SSO = previous;
    }
  });

  test("honors shared service endpoints and retains AWS service error details", async () => {
    const directory = await fs.mkdtemp(path.join(os.tmpdir(), "awsesh-client-test-"));
    let attempts = 0;
    const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch(request) {
      expect(new URL(request.url).pathname).toBe("/portal/assignment/accounts");
      attempts++;
      return Response.json({ Message: "Service unavailable", reason: "fixture" }, {
        status: 503,
        headers: { "x-amzn-errortype": "FixtureException", "x-amzn-requestid": "request-123" },
      });
    } });
    const settings = {
      AWS_CONFIG_FILE: path.join(directory, "config"),
      AWS_PROFILE: "fixture",
      AWS_ENDPOINT_URL: undefined,
      AWS_ENDPOINT_URL_SSO: undefined,
      AWS_MAX_ATTEMPTS: undefined,
      AWS_USE_FIPS_ENDPOINT: undefined,
      AWS_USE_DUALSTACK_ENDPOINT: undefined,
      AWS_IGNORE_CONFIGURED_ENDPOINT_URLS: undefined,
      HTTPS_PROXY: "http://127.0.0.1:1",
      https_proxy: "http://127.0.0.1:1",
    };
    const previous = new Map(Object.keys(settings).map((name) => [name, process.env[name]]));
    for (const [name, value] of Object.entries(settings)) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
    try {
      await fs.writeFile(settings.AWS_CONFIG_FILE, [
        "[profile fixture]", "services = local", "max_attempts = 2",
        "[services local]", "sso =", `  endpoint_url = ${server.url.href}portal`,
      ].join("\n"));
      const request = () => new AWSClient("us-east-1").listAccounts("synthetic-token");
      await expect(request()).rejects.toMatchObject({
        name: "FixtureException", message: "Service unavailable", reason: "fixture",
        $fault: "client", $metadata: { attempts: 2, requestId: "request-123", httpStatusCode: 503 },
      });
      expect(attempts).toBe(2);
      process.env.AWS_USE_FIPS_ENDPOINT = "true";
      await expect(request()).rejects.toThrow("FIPS and custom endpoint are not supported");
      expect(attempts).toBe(2);
    } finally {
      server.stop(true);
      for (const [name, value] of previous) {
        if (value === undefined) delete process.env[name];
        else process.env[name] = value;
      }
      await fs.rm(directory, { recursive: true, force: true });
    }
  });
});
