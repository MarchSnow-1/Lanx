// Lanx 前台账号入口：点击用户图标直接跳转 /admin，已登录时在旁侧提供退出按钮
//
// Lanx dashboard account entry: clicking the user icon navigates to /admin, with an adjacent logout button when signed in

import { LogOut, UserRound } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { setAuthStatus, useAuthStatus } from "@/lib/auth";
import { logout } from "@/lib/lanx-api";
import { resetQueryCache } from "@/lib/queryClient";
export function AccountMenu() {
	const { t } = useTranslation();
	const navigate = useNavigate();
	const location = useLocation();
	const authenticated = useAuthStatus() === "authenticated";

	const handleLogout = () => {
		void (async () => {
			try {
				await logout();
			} catch {
				// 登出请求失败时仍在本地退出，未送达服务端的会话随 Cookie 过期失效
				// Sign out locally even if the request fails; the session that did not reach the server expires with its cookie
			} finally {
				resetQueryCache();
				setAuthStatus("anonymous");
				if (location.pathname.startsWith("/admin")) {
					navigate(
						`/login?next=${encodeURIComponent(`${location.pathname}${location.search}`)}`,
						{ replace: true },
					);
				}
			}
		})();
	};

	return (
		<div className="flex items-center gap-2">
			<Button
				variant="outline"
				size="sm"
				onClick={() => navigate("/admin")}
				className="cursor-pointer rounded-full bg-white px-[9px] hover:bg-accent/50 dark:bg-black dark:hover:bg-accent/50"
				title={authenticated ? t("lanx.admin.entry") : t("login")}
				aria-label={authenticated ? t("lanx.admin.entry") : t("login")}
			>
				<UserRound className="size-4" />
			</Button>
			{authenticated ? (
				<Button
					variant="outline"
					size="sm"
					onClick={handleLogout}
					className="cursor-pointer rounded-full bg-white px-[9px] hover:bg-accent/50 dark:bg-black dark:hover:bg-accent/50"
					title={t("logout")}
					aria-label={t("logout")}
				>
					<LogOut className="size-4" />
				</Button>
			) : null}
		</div>
	);
}
