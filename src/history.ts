export interface HistoryEntry<T> {
  label: string;
  mergeKey?: string;
  timestamp: number;
  snapshot: T;
}

/**
 * Pile d'historique générique Annuler / Rétablir (Ctrl+Z / Ctrl+Y) avec regroupement
 * des frappes consécutives partageant la même `mergeKey` dans une fenêtre temporelle.
 */
export class UndoHistory<T> {
  private past: HistoryEntry<T>[] = [];
  private future: HistoryEntry<T>[] = [];
  private maxEntries: number;
  private mergeWindowMs: number;

  constructor(maxEntries = 100, mergeWindowMs = 800) {
    this.maxEntries = maxEntries;
    this.mergeWindowMs = mergeWindowMs;
  }

  clear(): void {
    this.past = [];
    this.future = [];
  }

  push(label: string, beforeSnapshot: T, mergeKey?: string): void {
    const now = Date.now();
    const top = this.past[this.past.length - 1];
    if (mergeKey && top && top.mergeKey === mergeKey && now - top.timestamp <= this.mergeWindowMs) {
      top.timestamp = now;
      top.label = label;
      this.future = [];
      return;
    }

    this.past.push({ label, mergeKey, timestamp: now, snapshot: beforeSnapshot });
    if (this.past.length > this.maxEntries) {
      this.past.shift();
    }
    this.future = [];
  }

  undo(currentSnapshot: T): { label: string; snapshot: T } | null {
    const entry = this.past.pop();
    if (!entry) return null;
    this.future.push({
      label: entry.label,
      timestamp: Date.now(),
      snapshot: currentSnapshot,
    });
    return { label: entry.label, snapshot: entry.snapshot };
  }

  redo(currentSnapshot: T): { label: string; snapshot: T } | null {
    const entry = this.future.pop();
    if (!entry) return null;
    this.past.push({
      label: entry.label,
      timestamp: Date.now(),
      snapshot: currentSnapshot,
    });
    return { label: entry.label, snapshot: entry.snapshot };
  }

  canUndo(): boolean {
    return this.past.length > 0;
  }

  canRedo(): boolean {
    return this.future.length > 0;
  }

  peekUndoLabel(): string | null {
    return this.past.length > 0 ? this.past[this.past.length - 1].label : null;
  }

  peekRedoLabel(): string | null {
    return this.future.length > 0 ? this.future[this.future.length - 1].label : null;
  }
}
