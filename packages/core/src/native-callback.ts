import { loadNativeFunction, parseNativeJson } from "./native-addon.js"

export function nativeCallback<T>(
  binding: string,
  operation: string,
  args: unknown[],
  callback?: Callback,
): Promise<T> {
  const call = loadNativeFunction(binding, operation)
  return callWithCallback((invoke) => call(...args, invoke), operation, callback)
}

type Callback = (request: string, payload?: string) => unknown | Promise<unknown>

export async function callWithCallback<T>(
  call: (invoke?: (args: [string, string | null]) => Promise<string>) => unknown,
  operation: string,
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
  try {
    return parseNativeJson(await call(callback && invoke), operation)
  } catch (error) {
    if (failures.length) throw failures[0].error
    throw error
  }
}
