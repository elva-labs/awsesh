import { loadNativeFunction } from "./native-addon.js"
import { serviceException } from "./sso-error.js"

const transportVariables = [
  "HOME", "USERPROFILE", "AWS_CONFIG_FILE", "AWS_PROFILE", "AWS_ENDPOINT_URL",
  "AWS_ENDPOINT_URL_SSO", "AWS_ENDPOINT_URL_SSO_OIDC", "AWS_IGNORE_CONFIGURED_ENDPOINT_URLS",
  "AWS_USE_FIPS_ENDPOINT", "AWS_USE_DUALSTACK_ENDPOINT", "AWS_MAX_ATTEMPTS", "AWS_CA_BUNDLE",
  "NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE", "NODE_TLS_REJECT_UNAUTHORIZED",
  "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "all_proxy", "no_proxy",
]

export function ssoEnvironment(): string {
  return JSON.stringify(Object.fromEntries(transportVariables.map((key) => [key, process.env[key]])))
}

export async function callNativeSso(
  region: string, operation: string, args: unknown[], signal?: AbortSignal,
): Promise<unknown> {
  const abortError = () => Object.assign(new Error("Request aborted"), { name: "AbortError" })
  if (signal?.aborted) throw abortError()
  const createRequest = loadNativeFunction("createNativeSsoRequest", "SSO")
  const request = createRequest()
  if (!request || typeof request !== "object" || !("run" in request) || typeof request.run !== "function"
    || !("cancel" in request) || typeof request.cancel !== "function") {
    throw new Error("Invalid native SSO request")
  }
  const cancel = request.cancel.bind(request)
  signal?.addEventListener("abort", cancel, { once: true })
  try {
    const json: unknown = await request.run(region, operation, JSON.stringify(args), ssoEnvironment())
    if (signal?.aborted) throw abortError()
    return decodeSso(ssoRecord(JSON.parse(ssoString(json))), operation)
  } finally {
    signal?.removeEventListener("abort", cancel)
  }
}

export function nativeSsoUrl(operation: string, args: unknown[]): string {
  const call = loadNativeFunction("nativeSsoUrl", "SSO")
  return ssoString(decodeSso(ssoRecord(JSON.parse(ssoString(call(operation, JSON.stringify(args))))), operation))
}

export function decodeSso(envelope: Record<string, unknown>, operation: string): unknown {
  if ("error" in envelope) {
    const details = ssoRecord(envelope.error)
    const name = ssoString(details.name)
    const message = ssoString(details.message)
    if (name === "TypeError") throw new TypeError(message)
    if (typeof details.status === "number") {
      const service = operation === "startSSOLogin" || operation === "pollForToken" ? "ssooidc" : "sso"
      throw serviceException(service, name, message, details.status, details.service)
    }
    const error = new Error(message)
    error.name = name
    throw error
  }
  if (!("result" in envelope)) throw new Error("Invalid native SSO response")
  return envelope.result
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
