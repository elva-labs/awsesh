type Service = "sso" | "ssooidc"

interface Metadata {
  httpStatusCode: number
  requestId: string | undefined
  extendedRequestId: string | undefined
  cfId: string | undefined
  attempts: number | undefined
  totalRetryDelay: number | undefined
}

class ServiceException extends Error {
  $response = undefined
  $retryable = undefined

  constructor(name: string, message: string, readonly $fault: "client" | "server", readonly $metadata: Metadata) {
    super(message)
    this.name = name
  }
}

class SSOServiceException extends ServiceException {
  static readonly shapeId: string = "smithy.ts.sdk.synthetic.com.amazonaws.sso#SSOServiceException"
}

class SSOOIDCServiceException extends ServiceException {
  static readonly shapeId: string = "smithy.ts.sdk.synthetic.com.amazonaws.ssooidc#SSOOIDCServiceException"
}

const serviceClasses = { sso: SSOServiceException, ssooidc: SSOOIDCServiceException }
const modeledExceptions = {
  sso: new Set(["InvalidRequestException", "ResourceNotFoundException", "TooManyRequestsException", "UnauthorizedException"]),
  ssooidc: new Set([
    "AccessDeniedException", "AuthorizationPendingException", "ExpiredTokenException", "InternalServerException",
    "InvalidClientException", "InvalidClientMetadataException", "InvalidGrantException", "InvalidRedirectUriException",
    "InvalidRequestException", "InvalidRequestRegionException", "InvalidScopeException", "SlowDownException",
    "UnauthorizedClientException", "UnsupportedGrantTypeException",
  ]),
}
type ExceptionConstructor = new (...args: ConstructorParameters<typeof ServiceException>) => ServiceException
const classes = new Map<string, ExceptionConstructor>()

function exceptionClass(service: Service, name: string): ExceptionConstructor {
  const base: ExceptionConstructor = serviceClasses[service]
  if (!modeledExceptions[service].has(name)) return base
  const shapeId = `com.amazonaws.${service}#${name}`
  const existing = classes.get(shapeId)
  if (existing) return existing
  // Smithy recognizes modeled exceptions by their shape ID across SDK versions.
  class ModeledException extends base {
    static readonly shapeId = shapeId
  }
  Object.defineProperty(ModeledException, "name", { value: name })
  classes.set(shapeId, ModeledException)
  return ModeledException
}

function record(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? Object.fromEntries(Object.entries(value)) : {}
}

export function serviceException(service: Service, name: string, message: string, status: number, details: unknown): Error {
  const { requestId, extendedRequestId, cfId, attempts, totalRetryDelay, fields } = record(details)
  const Exception = exceptionClass(service, name)
  const error = new Exception(name, message, name === "InternalServerException" ? "server" : "client", {
    httpStatusCode: status,
    requestId: typeof requestId === "string" ? requestId : undefined,
    extendedRequestId: typeof extendedRequestId === "string" ? extendedRequestId : undefined,
    cfId: typeof cfId === "string" ? cfId : undefined,
    attempts: typeof attempts === "number" ? attempts : undefined,
    totalRetryDelay: typeof totalRetryDelay === "number" ? totalRetryDelay : undefined,
  })
  for (const [field, value] of Object.entries(record(fields))) {
    if (field !== "Message" && !field.startsWith("$") && !(field in error)) {
      Object.defineProperty(error, field, { value, writable: true, enumerable: true, configurable: true })
    }
  }
  return error
}
