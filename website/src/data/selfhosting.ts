export type MethodId = 'compose' | 'helm' | 'airgap'
export interface Method {
  label: string
  title: string
  body: string
  points: string[]
  code: string
}
export interface MethodTab {
  id: MethodId
  label: string
}
export interface Piece {
  title: string
  note: string
  arrow: boolean
}
export interface Step {
  n: string
  title: string
  body: string
}

export const methods: Record<MethodId, Method> = {
  compose: {
    label: 'Docker Compose',
    title: 'Docker Compose',
    body: 'One machine, up to a few hundred people. The stack includes the API, Keycloak, PostgreSQL and Caddy, which gets HTTPS certificates automatically.',
    points: ['Copy deploy/.env.example to deploy/.env and set your addresses and secrets.', 'Start the stack. Migrations run once, in their own service.', 'Scale the API to two copies with --scale and set RATE_LIMIT_REPLICA_DIVISOR=2.'],
    code: 'cp deploy/.env.example deploy/.env\n# edit deploy/.env\n\ndocker compose \\\n  -f deploy/docker-compose.yml \\\n  --env-file deploy/.env \\\n  up -d --build',
  },
  helm: {
    label: 'Helm',
    title: 'Kubernetes with Helm',
    body: 'Where a cluster already exists. The chart runs two API replicas by default and applies migrations once, as a hook job.',
    points: ['Point two host names at your ingress: one for the API, one for sign-in.', 'Set your image repositories, TLS secret and mail server.', 'Put the values in a file and use -f, values.yaml documents all of them.'],
    code: 'helm install zeima deploy/helm/zeima \\\n  -n zeima --create-namespace \\\n  --set publicUrl=https://zeima.example.com \\\n  --set idUrl=https://id.zeima.example.com \\\n  --set ingress.className=nginx \\\n  --set ingress.tlsSecretName=zeima-tls \\\n  --set smtp.host=smtp.example.com',
  },
  airgap: {
    label: 'No internet',
    title: 'Closed networks',
    body: 'Build a bundle on a machine with internet access, carry it in, and install with Docker Compose or Helm from inside.',
    points: ['Make the bundle with deploy/airgap-bundle.sh on a connected machine.', 'Install with docker-compose.airgap.yml or the Helm chart.', 'Licensing works offline with a signed license file.'],
    code: '# on a machine with internet\ndeploy/airgap-bundle.sh\n\n# inside the closed network\ndocker compose \\\n  -f deploy/docker-compose.airgap.yml \\\n  up -d',
  },
}
const tabRows: [id: MethodId, label: string][] = [['compose', 'Docker Compose'], ['helm', 'Helm'], ['airgap', 'No internet']]
export const methodTabs: MethodTab[] = tabRows.map(([id, label]) => ({ id, label }))

export const pieces: Piece[] = [
  { title: 'Caddy or ingress', note: 'HTTPS in front of everything', arrow: true },
  { title: 'API', note: 'Node, Fastify, sync, presence', arrow: true },
  { title: 'Keycloak', note: 'Sign-in, organizations, roles, SSO', arrow: true },
  { title: 'PostgreSQL', note: 'One database each for the API and Keycloak', arrow: false },
]

export const afterSteps: Step[] = [
  { n: '01', title: 'Decide on registration', body: 'Choose whether people may register themselves or only join by invitation, before the first person signs in.' },
  { n: '02', title: 'Connect the app', body: 'In the desktop app, open Settings, Account, Server and enter your PUBLIC_URL.' },
  { n: '03', title: 'Add single sign-on', body: 'Entra ID, Google Workspace, SAML or LDAP and Active Directory, per organization, through Keycloak.' },
  { n: '04', title: 'Back up, then upgrade', body: 'Back up PostgreSQL first. Upgrades update the images, apply the realm when it changed, and can be rolled back.' },
]
