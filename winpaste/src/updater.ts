import { check, type Update } from "@tauri-apps/plugin-updater";

/** Dernière mise à jour trouvée, partagée entre la vérification automatique et les réglages. */
let found: Update | null = null;

/** Cherche une version plus récente. Renvoie null si l'application est à jour. */
export async function checkForUpdate(): Promise<Update | null> {
  found = await check();
  return found;
}

export function pendingUpdate(): Update | null {
  return found;
}
