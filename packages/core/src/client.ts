import { callNativeSso, nativeSsoUrl, ssoDate, ssoRecord, ssoString } from "./native-sso.js"
import type { SSOLoginInfo, Account, RoleCredentials, TokenResult } from "./types.js"

export class AWSClient {
  constructor(private readonly region: string) {}

  async startSSOLogin(startUrl: string): Promise<SSOLoginInfo> {
    const login = ssoRecord(await callNativeSso(this.region, "startSSOLogin", [startUrl]))
    if (typeof login.interval !== "number") throw new Error("Invalid native SSO response")
    return {
      verificationUri: ssoString(login.verificationUri),
      verificationUriComplete: ssoString(login.verificationUriComplete),
      userCode: ssoString(login.userCode),
      deviceCode: ssoString(login.deviceCode),
      interval: login.interval,
      clientId: ssoString(login.clientId),
      clientSecret: ssoString(login.clientSecret),
      expiresAt: ssoDate(login.expiresAt),
      startUrl,
    }
  }

  async pollForToken({ clientId, clientSecret, deviceCode }: SSOLoginInfo): Promise<TokenResult | null> {
    const result = await callNativeSso(this.region, "pollForToken", [{ clientId, clientSecret, deviceCode }])
    if (result === null) return null
    const token = ssoRecord(result)
    return { token: ssoString(token.token), expiresAt: ssoDate(token.expiresAt) }
  }

  async listAccounts(accessToken: string): Promise<Account[]> {
    const accounts = await callNativeSso(this.region, "listAccounts", [accessToken])
    if (!Array.isArray(accounts)) throw new Error("Invalid native SSO response")
    return accounts.map((result) => {
      const account = ssoRecord(result)
      return { accountId: ssoString(account.accountId), name: ssoString(account.name), roles: [], rolesLoaded: false }
    }).sort((a, b) => a.name.localeCompare(b.name))
  }

  async listAccountRoles(accessToken: string, accountId: string, signal?: AbortSignal): Promise<string[]> {
    const roles = await callNativeSso(this.region, "listAccountRoles", [accessToken, accountId], signal)
    if (!Array.isArray(roles)) throw new Error("Invalid native SSO response")
    return roles.map(ssoString)
  }

  async getRoleCredentials(accessToken: string, accountId: string, roleName: string): Promise<RoleCredentials> {
    const credentials = ssoRecord(await callNativeSso(this.region, "getRoleCredentials", [accessToken, accountId, roleName]))
    return {
      accessKeyId: ssoString(credentials.accessKeyId),
      secretAccessKey: ssoString(credentials.secretAccessKey),
      sessionToken: ssoString(credentials.sessionToken),
      expiration: ssoDate(credentials.expiration),
    }
  }

  getRegion(): string {
    return this.region
  }

  getDashboardURL(startUrl: string): string {
    return nativeSsoUrl("getDashboardURL", [startUrl])
  }

  getAccountURL(accountId: string, startUrl: string, roleName: string): string {
    return nativeSsoUrl("getAccountURL", [accountId, startUrl, roleName])
  }
}
