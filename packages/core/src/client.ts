import {
  SSOClient,
  ListAccountsCommand,
  ListAccountRolesCommand,
  GetRoleCredentialsCommand,
} from "@aws-sdk/client-sso"
import {
  SSOOIDCClient,
  RegisterClientCommand,
  StartDeviceAuthorizationCommand,
  CreateTokenCommand,
} from "@aws-sdk/client-sso-oidc"
import { callNativeSso, ssoDate, ssoRecord, ssoString, trackDefaultSsoClient } from "./native-sso.js"
import type { SSOLoginInfo, Account, RoleCredentials, TokenResult } from "./types.js"

export class AWSClient {
  private sso?: SSOClient
  private oidc?: SSOOIDCClient

  constructor(private readonly region: string) {}

  private get ssoClient() {
    return this.sso ??= trackDefaultSsoClient(new SSOClient({ region: this.region }))
  }

  private get oidcClient() {
    return this.oidc ??= trackDefaultSsoClient(new SSOOIDCClient({ region: this.region }))
  }

  async startSSOLogin(startUrl: string): Promise<SSOLoginInfo> {
    const native = await callNativeSso(this.oidcClient, "SSO_OIDC", "startSSOLogin", [startUrl])
    if (native) {
      const login = ssoRecord(native.result)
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

    const registerResp = await this.oidcClient.send(
      new RegisterClientCommand({
        clientName: "awsesh",
        clientType: "public",
      })
    )

    const deviceResp = await this.oidcClient.send(
      new StartDeviceAuthorizationCommand({
        clientId: registerResp.clientId,
        clientSecret: registerResp.clientSecret,
        startUrl,
      })
    )

    return {
      verificationUri: deviceResp.verificationUri ?? "",
      verificationUriComplete: deviceResp.verificationUriComplete ?? "",
      userCode: deviceResp.userCode ?? "",
      deviceCode: deviceResp.deviceCode ?? "",
      interval: deviceResp.interval ?? 5,
      clientId: registerResp.clientId ?? "",
      clientSecret: registerResp.clientSecret ?? "",
      expiresAt: new Date(Date.now() + (deviceResp.expiresIn ?? 600) * 1000),
      startUrl,
    }
  }

  async pollForToken(info: SSOLoginInfo): Promise<TokenResult | null> {
    try {
      const client = this.oidcClient
      const { clientId, clientSecret, deviceCode } = info
      const native = await callNativeSso(
        client, "SSO_OIDC", "pollForToken", [{ clientId, clientSecret, deviceCode }],
      )
      if (native) {
        if (native.result === null) return null
        const token = ssoRecord(native.result)
        return { token: ssoString(token.token), expiresAt: ssoDate(token.expiresAt) }
      }

      const response = await client.send(
        new CreateTokenCommand({
          clientId,
          clientSecret,
          grantType: "urn:ietf:params:oauth:grant-type:device_code",
          deviceCode,
        })
      )

      if (!response.accessToken) return null

      const expiresIn = response.expiresIn ?? 28800
      return {
        token: response.accessToken,
        expiresAt: new Date(Date.now() + expiresIn * 1000),
      }
    } catch (error: unknown) {
      const err = error as { name?: string }
      if (err.name === "AuthorizationPendingException") {
        return null
      }
      if (err.name === "SlowDownException") {
        return null
      }
      if (err.name === "ExpiredTokenException") {
        throw new Error("Device code expired - please try again")
      }
      throw error
    }
  }

  async listAccounts(accessToken: string): Promise<Account[]> {
    const accounts: Account[] = []
    const native = await callNativeSso(this.ssoClient, "SSO", "listAccounts", [accessToken])
    if (native) {
      if (!Array.isArray(native.result)) throw new Error("Invalid native SSO response")
      for (const result of native.result) {
        const account = ssoRecord(result)
        accounts.push({ accountId: ssoString(account.accountId), name: ssoString(account.name), roles: [], rolesLoaded: false })
      }
      accounts.sort((a, b) => a.name.localeCompare(b.name))
      return accounts
    }

    let nextToken: string | undefined

    do {
      const response = await this.ssoClient.send(
        new ListAccountsCommand({ accessToken, nextToken })
      )

      for (const acc of response.accountList ?? []) {
        accounts.push({
          accountId: acc.accountId ?? "",
          name: acc.accountName ?? "",
          roles: [],
          rolesLoaded: false,
        })
      }

      nextToken = response.nextToken
    } while (nextToken)

    accounts.sort((a, b) => a.name.localeCompare(b.name))
    return accounts
  }

  async listAccountRoles(accessToken: string, accountId: string, signal?: AbortSignal): Promise<string[]> {
    if (signal === undefined) {
      const native = await callNativeSso(this.ssoClient, "SSO", "listAccountRoles", [accessToken, accountId])
      if (native) {
        if (!Array.isArray(native.result)) throw new Error("Invalid native SSO response")
        return native.result.map(ssoString).sort()
      }
    }

    const roles: string[] = []
    let nextToken: string | undefined

    do {
      const response = await this.ssoClient.send(
        new ListAccountRolesCommand({ accessToken, accountId, nextToken }),
        { abortSignal: signal }
      )

      for (const role of response.roleList ?? []) {
        if (role.roleName) roles.push(role.roleName)
      }

      nextToken = response.nextToken
    } while (nextToken)

    roles.sort()
    return roles
  }

  async getRoleCredentials(
    accessToken: string,
    accountId: string,
    roleName: string
  ): Promise<RoleCredentials> {
    const native = await callNativeSso(
      this.ssoClient, "SSO", "getRoleCredentials", [accessToken, accountId, roleName],
    )
    if (native) {
      const credentials = ssoRecord(native.result)
      return {
        accessKeyId: ssoString(credentials.accessKeyId),
        secretAccessKey: ssoString(credentials.secretAccessKey),
        sessionToken: ssoString(credentials.sessionToken),
        expiration: ssoDate(credentials.expiration),
      }
    }

    const response = await this.ssoClient.send(
      new GetRoleCredentialsCommand({ accessToken, accountId, roleName })
    )

    const creds = response.roleCredentials
    if (!creds) {
      throw new Error(`No credentials returned for ${accountId}/${roleName}`)
    }

    return {
      accessKeyId: creds.accessKeyId ?? "",
      secretAccessKey: creds.secretAccessKey ?? "",
      sessionToken: creds.sessionToken ?? "",
      expiration: new Date(creds.expiration ?? Date.now()),
    }
  }

  getRegion(): string {
    return this.region
  }

  getDashboardURL(startUrl: string): string {
    const portalUrl = startUrl.replace(/\/start\/?$/, "")
    return `${portalUrl}/start/#/?tab=accounts`
  }

  getAccountURL(
    accountId: string,
    startUrl: string,
    roleName: string
  ): string {
    const portalUrl = startUrl.replace(/\/start\/?$/, "")
    return `${portalUrl}/start/#/console?account_id=${accountId}&role_name=${roleName}`
  }
}
