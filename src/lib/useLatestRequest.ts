import { onSettled } from "solid-js";

/** An obsolete request cannot update data, errors, or the next request's spinner. */
export function createLatestRequest() {
  let active: symbol | undefined;
  return {
    invalidate() {
      active = undefined;
    },
    async run<T>(
      load: () => Promise<T>,
      success: (result: T) => void,
      failure: (message: string) => void,
      finish?: () => void,
    ) {
      const request = Symbol();
      active = request;
      try {
        const result = await load();
        if (active === request) success(result);
      } catch (error) {
        if (active === request) failure(error instanceof Error ? error.message : String(error));
      } finally {
        if (active === request) finish?.();
      }
    },
  };
}

export function useLatestRequest() {
  const request = createLatestRequest();
  onSettled(() => request.invalidate);
  return request;
}
