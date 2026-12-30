export interface ReleaseAsset { name: string; browser_download_url: string }
export interface GithubRelease {
    tag_name: string
    published_at?: string
    draft: boolean
    prerelease: boolean
    assets: ReleaseAsset[]
}

// Integrated releases have a different layout. Match the signed updater.
export function brownDustXReleases(releases: GithubRelease[]) {
    const candidates = releases.flatMap(release => {
        const { tag_name: tag, assets } = release
        if (release.draft || release.prerelease || !/^v\d+(?:\.\d+){2,3}$/.test(tag)) return []
        const version = tag.slice(1)
        const parts = version.split('.').map(BigInt)
        if (parts.some(n => n > BigInt('18446744073709551615'))) return []
        const name = 'BrownDustX-' + version + '.zip'
        const url = 'https://github.com/LLsetnow/BrownDustPlugin/releases/download/' + tag + '/' + name
        const matches = ['', '.sig'].every(ext => assets.some(
            a => a.name === name + ext && a.browser_download_url === url + ext
        ))
        return matches ? [{ version: tag, published_at: release.published_at, downloadUrl: url, parts }] : []
    })
    return candidates.sort((a, b) => {
        for (let i = 0; i < 4; i++) {
            const delta = (b.parts[i] ?? BigInt(0)) - (a.parts[i] ?? BigInt(0))
            if (delta !== BigInt(0)) return Number(delta)
        }
        return 0
    })
}
