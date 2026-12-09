import { describe, expect, test } from "bun:test";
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
});
