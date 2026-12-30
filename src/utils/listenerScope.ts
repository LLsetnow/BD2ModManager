// Registration may complete after the view has gone away or been reactivated.
export function listenerScope() {
    let generation = 0
    let unsubscribe: (() => void) | undefined

    function stop() {
        generation++
        unsubscribe?.()
        unsubscribe = undefined
    }

    async function start(register: (active: () => boolean) => Promise<() => void>) {
        stop()
        const current = generation
        const active = () => generation === current
        const release = await register(active)
        if (active()) unsubscribe = release
        else release()
    }

    return { start, stop }
}
