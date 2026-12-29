export function cachedFormatter<T extends object>(capacity: number, create: (key: string) => T) {
  if (!Number.isSafeInteger(capacity) || capacity < 1) throw new RangeError("Invalid formatter limit");
  const values = new Map<string, T>();
  return (key: string) => {
    const value = values.get(key) ?? create(key);
    values.delete(key);
    if (values.size >= capacity) {
      const oldest = values.keys().next();
      if (!oldest.done) values.delete(oldest.value);
    }
    values.set(key, value);
    return value;
  };
}
