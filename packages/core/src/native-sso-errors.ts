import {
  InvalidRequestException as InvalidPortalRequestException,
  ResourceNotFoundException,
  SSOServiceException,
  TooManyRequestsException,
  UnauthorizedException,
} from "@aws-sdk/client-sso"
import {
  AccessDeniedException,
  AuthorizationPendingException,
  ExpiredTokenException,
  InternalServerException,
  InvalidClientException,
  InvalidClientMetadataException,
  InvalidGrantException,
  InvalidRedirectUriException,
  InvalidRequestException as InvalidOidcRequestException,
  InvalidRequestRegionException,
  InvalidScopeException,
  SlowDownException,
  SSOOIDCServiceException,
  UnauthorizedClientException,
  UnsupportedGrantTypeException,
} from "@aws-sdk/client-sso-oidc"

interface ExceptionOptions {
  message: string
  $metadata: { httpStatusCode: number }
}

type ExceptionConstructor = new (options: ExceptionOptions) => Error

const portalExceptions = new Map<string, ExceptionConstructor>([
  ["InvalidRequestException", InvalidPortalRequestException],
  ["ResourceNotFoundException", ResourceNotFoundException],
  ["TooManyRequestsException", TooManyRequestsException],
  ["UnauthorizedException", UnauthorizedException],
])

const oidcExceptions = new Map<string, ExceptionConstructor>([
  ["AccessDeniedException", AccessDeniedException],
  ["AuthorizationPendingException", AuthorizationPendingException],
  ["ExpiredTokenException", ExpiredTokenException],
  ["InternalServerException", InternalServerException],
  ["InvalidClientException", InvalidClientException],
  ["InvalidClientMetadataException", InvalidClientMetadataException],
  ["InvalidGrantException", InvalidGrantException],
  ["InvalidRedirectUriException", InvalidRedirectUriException],
  ["InvalidRequestException", InvalidOidcRequestException],
  ["InvalidRequestRegionException", InvalidRequestRegionException],
  ["InvalidScopeException", InvalidScopeException],
  ["SlowDownException", SlowDownException],
  ["UnauthorizedClientException", UnauthorizedClientException],
  ["UnsupportedGrantTypeException", UnsupportedGrantTypeException],
])

export function nativeSsoError(service: "SSO" | "SSO_OIDC", name: string, message: string, status: unknown): Error {
  if (typeof status === "number" && Number.isInteger(status) && status >= 100 && status <= 599) {
    const options = { message, $metadata: { httpStatusCode: status } }
    const exceptions = service === "SSO" ? portalExceptions : oidcExceptions
    const ModeledException = exceptions.get(name)
    if (ModeledException) return new ModeledException(options)

    const ServiceException = service === "SSO" ? SSOServiceException : SSOOIDCServiceException
    return new ServiceException({ ...options, name: name === "Error" ? "Unknown" : name, $fault: "client" })
  }

  if (name === "TypeError") return new TypeError(message)
  const error = new Error(message)
  error.name = name
  return error
}
