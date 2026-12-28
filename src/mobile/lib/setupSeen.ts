// The first run belongs to the installation, not to a workspace: each workspace has its own data, so an
// organization's has no country saved even after the setup was finished or skipped.
const KEY = 'zeima.setupDone'

type Store = Pick<Storage, 'getItem' | 'setItem'>

export const setupSeen = (store: Store = localStorage) => store.getItem(KEY) === '1'
export const markSetupSeen = (store: Store = localStorage) => store.setItem(KEY, '1')
