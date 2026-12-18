// 前台全局 Toast 出口：仅在非管理后台路由渲染 Sonner，避免与管理端自带的暗色 Toaster 重复
//
// Dashboard global toast outlet: renders Sonner only outside admin routes so it does not duplicate the admin app's dark Toaster

import { useLocation } from "react-router-dom";
import { Toaster } from "sonner";

export function GlobalToaster() {
	const { pathname } = useLocation();
	if (pathname === "/admin" || pathname.startsWith("/admin/")) {
		return null;
	}

	return (
		<Toaster
			duration={1000}
			toastOptions={{
				classNames: {
					default:
						"w-fit rounded-full px-2.5 py-1.5 bg-neutral-100 border border-neutral-200 backdrop-blur-xl shadow-none",
				},
			}}
			position="top-center"
			className={"lanx-global-toaster flex items-center justify-center"}
		/>
	);
}
