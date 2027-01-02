// Coalesce folder changes while an update is in flight, but always reload
// the newly installed catalog before syncing the integration metadata.
export function createCatalogRefreshQueue(
    update: () => Promise<unknown>,
    reload: () => Promise<unknown>,
    sync: () => void,
) {
    let pending = false
    let running: Promise<void> | undefined
    function request(): Promise<void> {
        pending = true
        if (running) return running
        running = Promise.resolve().then(async () => {
            while (pending) {
                pending = false
                try {
                    await update()
                } finally {
                    await reload()
                }
                sync()
            }
        }).finally(() => {
            running = undefined
            if (pending) void request()
        })
        return running
    }
    return request
}
