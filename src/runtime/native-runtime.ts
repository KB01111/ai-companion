import { Store } from "@/lib/store";

/** Selected once from the native build before either window mounts its chat. */
export const nativePrimeRuntime = new Store(false);
