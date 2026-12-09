import { loadNativeFunction, parseNativeJson } from "./native-addon.js"

export function nativeCallback<T>(
  binding: string,
  operation: string,
  args: unknown[],
  callback?: Callback,
): Promise<T> {
  const call = loadNativeFunction(binding, operation)
  return callWithCallback<T, T>((invoke) => call(...args, invoke), operation, (result) => result, callback)
}

type Callback = (request: string, payload?: string) => unknown | Promise<unknown>

interface CredentialFailure {
  message: string
  errors?: CredentialFailure[]
}

export function nativeCredentials<T>(args: unknown[], callback?: Callback): Promise<T> {
  const call = loadNativeFunction("nativeCredentials", "credentials")
  return callWithCallback<{ result: T } | { error: CredentialFailure }, T>(
    (invoke) => call(...args, invoke), "credentials", (envelope, failure) => {
      if ("result" in envelope) return envelope.result
      function convert(error: CredentialFailure, cause?: { error: unknown }): unknown {
        if (!error.errors) return cause ? cause.error : new Error(error.message)
        return new AggregateError(error.errors.map((item, index) => convert(item, index === 0 ? cause : undefined)), error.message)
      }
      throw convert(envelope.error, failure)
    }, callback,
  )
}

async function callWithCallback<NativeResult, T>(
  call: (invoke?: (args: [string, string | null]) => Promise<string>) => unknown,
  operation: string,
  decode: (result: NativeResult, failure?: { error: unknown }) => T,
  callback?: Callback,
): Promise<T> {
  const failures: { error: unknown }[] = []
  async function invoke([request, payload]: [string, string | null]): Promise<string> {
    try {
      return JSON.stringify(await callback?.(request, payload ?? undefined)) ?? "null"
    } catch (error) {
      failures.push({ error })
      return "null"
    }
  }
  let result: NativeResult
  try {
    result = parseNativeJson(await call(callback && invoke), operation)
  } catch (error) {
    if (failures.length) throw failures[0].error
    throw error
  }
  return decode(result, failures[0])
}
