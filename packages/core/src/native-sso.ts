import { SSOClient } from "@aws-sdk/client-sso"
import { SSOOIDCClient } from "@aws-sdk/client-sso-oidc"
import { loadNativeFunction } from "./native-addon.js"
import { nativeSsoError } from "./native-sso-errors.js"

type Client = SSOClient | SSOOIDCClient
type Operation = "startSSOLogin" | "pollForToken" | "listAccounts" | "listAccountRoles" | "getRoleCredentials"

const clientDefaults = new WeakMap<Client, {
  endpointProvider: Client["config"]["endpointProvider"]
  configuredEndpoint: Client["config"]["serviceConfiguredEndpoint"]
  requestHandler: Client["config"]["requestHandler"]
  handle: Client["config"]["requestHandler"]["handle"]
  retryStrategy: Client["config"]["retryStrategy"]
}>()
const portalSend = SSOClient.prototype.send
const oidcSend = SSOOIDCClient.prototype.send
const transportEnvironment = [
  "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy",
  "NODE_EXTRA_CA_CERTS", "NODE_TLS_REJECT_UNAUTHORIZED", "AWS_CA_BUNDLE", "SSL_CERT_FILE", "SSL_CERT_DIR",
  "AWS_RETRY_MODE", "AWS_MAX_ATTEMPTS", "AWS_DEFAULTS_MODE", "AWS_NEW_RETRIES_2026",
]
let nativeSso: ReturnType<typeof loadNativeFunction> | null | undefined

export function trackDefaultSsoClient<T extends Client>(client: T): T {
  clientDefaults.set(client, {
    endpointProvider: client.config.endpointProvider,
    configuredEndpoint: client.config.serviceConfiguredEndpoint,
    requestHandler: client.config.requestHandler,
    handle: client.config.requestHandler.handle,
    retryStrategy: client.config.retryStrategy,
  })
  return client
}

function ssoBinding() {
  if (nativeSso === undefined) {
    try {
      nativeSso = loadNativeFunction("nativeSso", "SSO")
    } catch {
      nativeSso = null
    }
  }
  return nativeSso
}

async function nativeEndpoint(client: Client, service: "SSO" | "SSO_OIDC") {
  const defaults = clientDefaults.get(client)
  const config = client.config
  if (!defaults || client.send !== (service === "SSO" ? portalSend : oidcSend)
    || config.endpoint || config.isCustomEndpoint
    || ("ignoreConfiguredEndpointUrls" in config && config.ignoreConfiguredEndpointUrls)
    || config.endpointProvider !== defaults.endpointProvider
    || config.serviceConfiguredEndpoint !== defaults.configuredEndpoint
    || config.retryStrategy !== defaults.retryStrategy
    || config.requestHandler !== defaults.requestHandler || config.requestHandler.handle !== defaults.handle) return

  // The transports do not use the same proxy, TLS, or retry configuration.
  if (transportEnvironment.some((key) => process.env[key])) return

  try {
    if (!config.serviceConfiguredEndpoint) return
    const [fips, dualstack, attempts, retryMode, defaultsMode, region] = await Promise.all([
      config.useFipsEndpoint(), config.useDualstackEndpoint(), config.maxAttempts(),
      typeof config.retryMode === "function" ? config.retryMode() : config.retryMode,
      typeof config.defaultsMode === "function" ? config.defaultsMode() : config.defaultsMode,
      config.region(),
    ])
    if (fips || dualstack || attempts !== 3 || retryMode !== "standard" || defaultsMode !== "legacy") return

    const configured = await config.serviceConfiguredEndpoint()
    // Shared-profile endpoints and injected providers stay with the AWS SDK.
    const environment = process.env[`AWS_ENDPOINT_URL_${service}`] || process.env.AWS_ENDPOINT_URL
    if (configured && configured !== environment) return

    const endpoint = config.endpointProvider({ Region: region, UseFIPS: false, UseDualStack: false, Endpoint: configured })
    const { url, headers } = endpoint
    if (headers && Object.keys(headers).length) return
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.search || url.hash) return
    return { region, endpoint: url.href }
  } catch {
    // Let the AWS SDK report any configuration errors.
    return undefined
  }
}

export async function callNativeSso(
  client: Client, service: "SSO" | "SSO_OIDC", operation: Operation, args: unknown[],
): Promise<{ result: unknown } | undefined> {
  const call = ssoBinding()
  if (!call) return
  const resolved = await nativeEndpoint(client, service)
  if (!resolved) return

  // Once dispatched, do not replay requests through a different transport.
  const json = await call(resolved.region, operation, JSON.stringify(args), resolved.endpoint)
  if (typeof json !== "string") throw new Error("Invalid native SSO response")
  const envelope = ssoRecord(JSON.parse(json))
  if ("error" in envelope) {
    const details = ssoRecord(envelope.error)
    const name = ssoString(details.name)
    const message = ssoString(details.message)
    if (operation === "getRoleCredentials" && name === "Error" && details.status === undefined
      && message === "No credentials returned" && typeof args[1] === "string" && typeof args[2] === "string") {
      throw new Error(`No credentials returned for ${args[1]}/${args[2]}`)
    }
    throw nativeSsoError(service, name, message, details.status)
  }
  if (!("result" in envelope)) throw new Error("Invalid native SSO response")
  return { result: envelope.result }
}

export function ssoRecord(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error("Invalid native SSO response")
  }
  return Object.fromEntries(Object.entries(value))
}

export function ssoString(value: unknown): string {
  if (typeof value !== "string") throw new Error("Invalid native SSO response")
  return value
}

export function ssoDate(value: unknown): Date {
  const date = new Date(ssoString(value))
  if (Number.isNaN(date.getTime())) throw new Error("Invalid native SSO response")
  return date
}
