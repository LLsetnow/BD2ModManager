export type GameChannel = 'pc' | 'gpg' | 'pc2'

export function inferChannelFromPath(gameDirectory: string | null | undefined): GameChannel {
  const leaf = gameDirectory?.trim().replace(/[\\/]+$/, '').split(/[\\/]/).pop()?.toLowerCase()
  if (leaf === 'browndust2_10000001') return 'gpg'
  if (leaf === 'browndust2_10000003') return 'pc2'
  return 'pc'
}
