import { failure } from '../worker/protocol.js'

/** Same namespace as package::path. Case, Unicode and percent escapes are source data. */
export function normalizePath(source: string): string {
  if (typeof source !== 'string' || source.length === 0 || /^[\\/]/u.test(source) || /[:\p{Cc}\p{Cs}]/u.test(source)) {
    throw failure('invalid_path', 'Expected a relative assembly path', 'assembly')
  }
  const parts = source.replaceAll('\\', '/').split('/').filter(part => part !== '' && part !== '.')
  if (!parts.length || parts.includes('..')) throw failure('invalid_path', 'Invalid assembly path component', 'assembly')
  return parts.join('/')
}
