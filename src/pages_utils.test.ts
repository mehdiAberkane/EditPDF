import { describe, expect, it } from "vitest";
import { UndoHistory } from "./history";
import {
  evaluatePasswordStrength,
  formatBytes,
  isPageOrderModified,
  moveItemInArray,
  parsePageRangesClient,
} from "./pages_utils";

describe("pages_utils", () => {
  it("formate correctement les tailles de fichiers", () => {
    expect(formatBytes(512)).toBe("512 o");
    expect(formatBytes(2048)).toBe("2.0 Ko");
    expect(formatBytes(2 * 1024 * 1024)).toBe("2.00 Mo");
  });

  it("détecte et déplace l'ordre des pages", () => {
    expect(isPageOrderModified([1, 2, 3])).toBe(false);
    const moved = moveItemInArray([1, 2, 3], 2, 0);
    expect(moved).toEqual([3, 1, 2]);
    expect(isPageOrderModified(moved)).toBe(true);
  });

  it("analyse les plages de pages", () => {
    expect(parsePageRangesClient("1-3, 5", 10)).toEqual([1, 2, 3, 5]);
    expect(parsePageRangesClient("3-1", 5)).toEqual([3, 2, 1]);
    expect(parsePageRangesClient("0", 5)).toBeNull();
    expect(parsePageRangesClient("6", 5)).toBeNull();
  });

  it("évalue la robustesse des mots de passe", () => {
    expect(evaluatePasswordStrength("")).toBe("empty");
    expect(evaluatePasswordStrength("court123")).toBe("weak");
    expect(evaluatePasswordStrength("motdepasselong")).toBe("medium");
    expect(evaluatePasswordStrength("PhraseSecrete2026!")).toBe("strong");
  });
});

describe("UndoHistory", () => {
  it("annule, rétablit et regroupe les frappes consécutives", () => {
    const history = new UndoHistory<string>(20, 5000);
    history.push("Saisie texte", "v0", "edit-1");
    history.push("Saisie texte", "v1", "edit-1"); // regroupé avec le précédent
    history.push("Rotation page 2", "v2");

    expect(history.peekUndoLabel()).toBe("Rotation page 2");
    const u1 = history.undo("v3");
    expect(u1).toEqual({ label: "Rotation page 2", snapshot: "v2" });

    const u2 = history.undo("v2");
    expect(u2).toEqual({ label: "Saisie texte", snapshot: "v0" });
    expect(history.canUndo()).toBe(false);

    const r1 = history.redo("v0");
    expect(r1).toEqual({ label: "Saisie texte", snapshot: "v2" });
    expect(history.peekRedoLabel()).toBe("Rotation page 2");
  });
});
