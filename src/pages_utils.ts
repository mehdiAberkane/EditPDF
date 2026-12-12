export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} o`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} Ko`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} Mo`;
}

export function isPageOrderModified(pageOrder: number[]): boolean {
  return pageOrder.some((origPage, idx) => origPage !== idx + 1);
}

export function moveItemInArray<T>(list: T[], fromIndex: number, toIndex: number): T[] {
  if (
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= list.length ||
    toIndex >= list.length ||
    fromIndex === toIndex
  ) {
    return [...list];
  }
  const copy = [...list];
  const [moved] = copy.splice(fromIndex, 1);
  copy.splice(toIndex, 0, moved);
  return copy;
}

export type PasswordStrength = "empty" | "weak" | "medium" | "strong";

export function evaluatePasswordStrength(pwd: string): PasswordStrength {
  if (!pwd) return "empty";
  if (pwd.length < 12) return "weak";
  if (pwd.length < 16 || !/[0-9]/.test(pwd) || !/[A-Z]/.test(pwd)) return "medium";
  return "strong";
}

export function parsePageRangesClient(spec: string, total: number): number[] | null {
  const trimmed = spec.trim();
  if (!trimmed || total <= 0) return null;
  const out: number[] = [];
  const seen = new Set<number>();

  for (const rawPart of trimmed.split(/[,;]/)) {
    const part = rawPart.trim();
    if (!part) continue;
    let a: number;
    let b: number;
    if (part.includes("-")) {
      const [s, e] = part.split("-").map((v) => v.trim());
      a = s === "" ? 1 : Number(s);
      b = e === "" ? total : Number(e);
    } else {
      a = Number(part);
      b = a;
    }
    if (!Number.isInteger(a) || !Number.isInteger(b) || a < 1 || b < 1 || a > total || b > total) {
      return null;
    }
    const step = a <= b ? 1 : -1;
    for (let p = a; step > 0 ? p <= b : p >= b; p += step) {
      if (!seen.has(p)) {
        seen.add(p);
        out.push(p);
      }
    }
  }
  return out.length > 0 ? out : null;
}
