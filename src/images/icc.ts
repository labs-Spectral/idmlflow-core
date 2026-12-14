/** Validate TIFF/PSD ICC profile header and tag extents before codec acquisition. */
export function validIccProfile(profile: Uint8Array, space: 'GRAY' | 'RGB ' | 'CMYK') {
  if (profile.length < 132) return false
  const view = new DataView(profile.buffer, profile.byteOffset, profile.byteLength)
  const signature = (offset: number) => String.fromCharCode(...profile.subarray(offset, offset + 4))
  if (view.getUint32(0) !== profile.length ||
      !['scnr', 'mntr', 'prtr', 'spac'].includes(signature(12)) || signature(16) !== space ||
      !['XYZ ', 'Lab '].includes(signature(20)) || signature(36) !== 'acsp') return false
  const count = view.getUint32(128)
  if (!count || count > Math.floor((profile.length - 132) / 12)) return false
  const tableEnd = 132 + count * 12
  let grayCurve = false
  for (let row = 132; row < tableEnd; row += 12) {
    const offset = view.getUint32(row + 4), size = view.getUint32(row + 8)
    if (offset % 4 !== 0 || offset < tableEnd || size < 8 || size > profile.length - offset) return false
    const name = signature(row)
    if (['kTRC', 'rTRC', 'gTRC', 'bTRC'].includes(name)) {
      if (size < 12) return false
      const type = signature(offset)
      const valid = type === 'curv' ? view.getUint32(offset + 8) <= (size - 12) / 2 :
        type === 'para' && [1, 3, 4, 5, 7][view.getUint16(offset + 8)] <= (size - 12) / 4
      if (!valid) return false
      grayCurve ||= name === 'kTRC'
    }
  }
  return space !== 'GRAY' || grayCurve
}
