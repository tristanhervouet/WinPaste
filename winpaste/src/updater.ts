import { check, type Update } from "@tauri-apps/plugin-updater";

/** Dernière mise à jour trouvée, partagée entre la vérification automatique et les réglages. */
let found: Update | null = null;
const listeners = new Set<(u: Update) => void>();

/** Cherche une version plus récente. Renvoie null si l'application est à jour. */
export async function checkForUpdate(): Promise<Update | null> {
  found = await check();
  if (found) listeners.forEach((f) => f(found!));
  return found;
}

export function pendingUpdate(): Update | null {
  return found;
}

/** Prévient à chaque fois qu'une vérification (automatique ou manuelle) trouve une mise à jour. */
export function onUpdateFound(f: (u: Update) => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}
