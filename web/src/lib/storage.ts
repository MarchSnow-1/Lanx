/**
 * 浏览器持久化是可选的：存储 getter 与其方法都可能抛错（隐私设置、沙箱框架或配额耗尽）；惰性解析存储使模块初始化不依赖浏览器访问
 * Browser persistence is optional: both the storage getter and its methods can throw (privacy settings, sandboxed frames, or exhausted quota); resolve storage lazily so module initialization does not depend on browser access
 */
function createSafeStorage(area: "localStorage" | "sessionStorage") {
	return {
		getItem(key: string): string | null {
			try {
				return window[area].getItem(key);
			} catch {
				return null;
			}
		},
		setItem(key: string, value: string): boolean {
			try {
				window[area].setItem(key, value);
				return true;
			} catch {
				return false;
			}
		},
		removeItem(key: string): boolean {
			try {
				window[area].removeItem(key);
				return true;
			} catch {
				return false;
			}
		},
	};
}

export const safeLocalStorage = createSafeStorage("localStorage");
export const safeSessionStorage = createSafeStorage("sessionStorage");
