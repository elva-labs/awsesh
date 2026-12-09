export * from "./types.js"
export { AWSClient } from "./client.js"
export { Credentials } from "./credentials.js"
export { Sessions } from "./sessions.js"
export { Storage } from "./storage.js"
export { createWorkflow } from "./workflow.js"
export { readNativeSnapshot, type NativeSnapshot } from "./native-snapshot.js"

import { AWSClient } from "./client.js"
import { createProfileOperations } from "./profile-sets.js"
import { createCredentialOperations } from "./workspace-credentials.js"
import { createStorageOperations } from "./workspace-storage.js"
import { registerWorkflowOptions } from "./workflow.js"
import type { AwseshOptions, SSOLoginInfo, SSOSession } from "./types.js"

export function createAwsesh(options: AwseshOptions) {
  const storage = createStorageOperations(options)
  const clientFor = (session: SSOSession) => new AWSClient(session.ssoRegion)
  const getRoleCredentials = (session: SSOSession, token: string, accountId: string, roleName: string) =>
    clientFor(session).getRoleCredentials(token, accountId, roleName)
  const awsesh = {
    ...storage,
    ...createCredentialOperations(options),
    ...createProfileOperations(options),
    sso: {
      startLogin: (session: SSOSession) => clientFor(session).startSSOLogin(session.startUrl),
      pollForToken: (session: SSOSession, loginInfo: SSOLoginInfo) => clientFor(session).pollForToken(loginInfo),
      listAccounts: (session: SSOSession, token: string) => clientFor(session).listAccounts(token),
      listRoles: (session: SSOSession, token: string, accountId: string, signal?: AbortSignal) =>
        clientFor(session).listAccountRoles(token, accountId, signal),
      getCredentials: getRoleCredentials,
      getDashboardUrl: (session: SSOSession) => clientFor(session).getDashboardURL(session.startUrl),
      getAccountUrl: (session: SSOSession, accountId: string, _token: string, roleName: string) =>
        clientFor(session).getAccountURL(accountId, session.startUrl, roleName),
    },
  }
  registerWorkflowOptions(awsesh, options)
  return awsesh
}

export type Awsesh = ReturnType<typeof createAwsesh>
