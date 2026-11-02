/** Keep old launch scripts working without silently choosing a different profile. */
export function compatibleEnvironment(source) {
  const result = { ...source };
  const suffixes = new Set(
    Object.keys(source).flatMap((key) => {
      if (key.startsWith("HELIOS_AI_")) return [key.slice(10)];
      if (key.startsWith("AI_COMPANION_")) return [key.slice(13)];
      return [];
    }),
  );
  for (const suffix of suffixes) {
    const canonical = `HELIOS_AI_${suffix}`;
    const legacy = `AI_COMPANION_${suffix}`;
    if (
      source[canonical] !== undefined &&
      source[legacy] !== undefined &&
      source[canonical] !== source[legacy]
    ) {
      throw new Error(`Conflicting ${canonical} and ${legacy}; set only one or use equal values.`);
    }
    result[canonical] = result[legacy] = source[canonical] ?? source[legacy];
  }
  return result;
}
