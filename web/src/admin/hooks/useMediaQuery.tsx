// 管理后台响应式断点 Hook，采用 890px 头部断点
// Admin responsive breakpoint hook using the 890px header breakpoint

import { useCallback, useSyncExternalStore } from "react";

export function useMediaQuery(query: string): boolean {
	const subscribe = useCallback(
		(callback: () => void) => {
			const result = matchMedia(query);
			result.addEventListener("change", callback);
			return () => result.removeEventListener("change", callback);
		},
		[query],
	);

	const getSnapshot = useCallback(() => matchMedia(query).matches, [query]);

	return useSyncExternalStore(subscribe, getSnapshot, () => false);
}
