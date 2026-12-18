// 管理后台数据加载 Hook：挂起时中止旧请求，并提供手动刷新入口
// Admin data loading hook: abort stale requests and expose a manual refresh entry

import {
	type Dispatch,
	type SetStateAction,
	useCallback,
	useEffect,
	useRef,
	useState,
} from "react";

export interface AsyncResource<T> {
	data: T | undefined;
	loading: boolean;
	error: unknown;
	refresh: () => void;
	setData: Dispatch<SetStateAction<T | undefined>>;
}

export function useAsyncResource<T>(
	loader: (signal: AbortSignal) => Promise<T>,
): AsyncResource<T> {
	const loaderRef = useRef(loader);
	loaderRef.current = loader;
	const [data, setData] = useState<T | undefined>(undefined);
	const [loading, setLoading] = useState(true);
	const [error, setError] = useState<unknown>(null);
	const [tick, setTick] = useState(0);

	useEffect(() => {
		const controller = new AbortController();
		let active = true;
		// tick 只用于触发重新加载，这里显式读取以满足依赖检查
		// tick only triggers a reload; read it explicitly to satisfy the dependency check
		void tick;
		setLoading(true);
		setError(null);
		loaderRef
			.current(controller.signal)
			.then((value) => {
				if (active) setData(value);
			})
			.catch((caught: unknown) => {
				if (!active) return;
				if (caught instanceof DOMException && caught.name === "AbortError")
					return;
				setError(caught);
			})
			.finally(() => {
				if (active) setLoading(false);
			});
		return () => {
			active = false;
			controller.abort();
		};
	}, [tick]);

	const refresh = useCallback(() => setTick((value) => value + 1), []);

	return { data, loading, error, refresh, setData };
}
