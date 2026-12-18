// 管理后台头部：桌面导航、移动抽屉、头像菜单与时间信息，链接映射到 /admin 路径
// Admin header: desktop navigation, mobile drawer, avatar menu and clock, mapped to /admin paths

import { Loader2, LogOut, Settings, UserRound } from "lucide-react";
import { DateTime } from "luxon";
import { useEffect, useRef, useState } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { LanguageToggle } from "@/admin/components/language-toggle";
import { ModeToggle } from "@/admin/components/mode-toggle";
import {
	Drawer,
	DrawerClose,
	DrawerContent,
	DrawerDescription,
	DrawerFooter,
	DrawerHeader,
	DrawerTitle,
	DrawerTrigger,
} from "@/admin/components/ui/drawer";
import {
	NavigationMenu,
	NavigationMenuItem,
	NavigationMenuLink,
	navigationMenuTriggerStyle,
} from "@/admin/components/ui/navigation-menu";
import { useAuth } from "@/admin/hooks/useAuth";
import { useMediaQuery } from "@/admin/hooks/useMediaQuery";
import { useAdminSettings } from "@/admin/hooks/useSettings";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { cn } from "@/admin/lib/utils";
import { LanxLogo } from "@/components/LanxLogo";
import animatedManUrl from "../assets/animated-man.webp";
import { Avatar, AvatarFallback } from "./ui/avatar";
import { Button } from "./ui/button";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuGroup,
	DropdownMenuItem,
	DropdownMenuLabel,
	DropdownMenuSeparator,
	DropdownMenuShortcut,
	DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { IconButton } from "./xui/icon-button";
import { NzNavigationMenuLink } from "./xui/navigation-menu";

const pages = [
	{ href: "/admin", labelKey: "Server" },
	{ href: "/admin/service", labelKey: "Service" },
	{ href: "/admin/notification", labelKey: "Notification" },
	{ href: "/admin/ddns", labelKey: "DDNS" },
	{ href: "/admin/server-group", labelKey: "ServerGroup" },
	{ href: "/admin/settings", labelKey: "Settings" },
];

// 桌面与移动端复用同一组导航项，保持相同顺序与激活规则
// Desktop and mobile reuse one navigation set; keep the same order and active rules
function isNavActive(pathname: string, href: string): boolean {
	if (href === "/admin") return pathname === "/admin";
	if (href === "/admin/notification") {
		return (
			pathname === "/admin/notification" ||
			pathname === "/admin/notification-group" ||
			pathname === "/admin/alert-rule"
		);
	}
	if (href === "/admin/settings") {
		return pathname.startsWith("/admin/settings");
	}
	return pathname === href;
}

export default function Header() {
	const { t } = useAdminTranslation();
	const { logout, loggingOut, profile } = useAuth();
	const { settings } = useAdminSettings();
	const location = useLocation();
	const isDesktop = useMediaQuery("(min-width: 890px)");
	const [open, setOpen] = useState(false);
	const [dropdownOpen, setDropdownOpen] = useState(false);
	const navigate = useNavigate();

	// 卡通人物同时尊重站点设置与外部脚本写入的全局开关
	// The mascot respects both the site setting and the global flag written by external scripts
	const disableAnimatedMan =
		settings.disable_cartoon || window.DisableAnimatedMan === true;

	const brand = (
		<span className="flex items-center">
			<LanxLogo className="h-7 w-auto" />
			<span className="sr-only">{t("nezha")}</span>
		</span>
	);

	return isDesktop ? (
		<header className="flex pt-8 px-4 dark:bg-black/40 bg-muted border-b-[1px] overflow-visible">
			<NavigationMenu
				className="flex flex-col items-start relative w-full mx-auto"
				style={{ maxWidth: "var(--admin-content-width, 1024px)" }}
			>
				{!disableAnimatedMan && (
					<img
						className={cn(
							"absolute right-0 z-[9999] top-11 w-20 scale-100 pointer-events-none",
							{
								hidden:
									location.pathname === "/admin/login" ||
									location.pathname === "/login",
							},
						)}
						alt=""
						src={animatedManUrl}
					/>
				)}
				<section className="w-full flex items-center justify-between">
					<div className="flex justify-between items-center w-full">
						<NavigationMenuLink
							asChild
							className={
								navigationMenuTriggerStyle() +
								" !text-foreground hover:opacity-60 transition-opacity"
							}
						>
							<Link to="/admin">{brand}</Link>
						</NavigationMenuLink>

						<div className="flex items-center gap-1">
							<a
								href="/"
								rel="noopener noreferrer"
								className="flex items-center text-nowrap gap-1 text-sm font-medium opacity-50 transition-opacity hover:opacity-100"
							>
								{t("BackToHome")}
							</a>
							<LanguageToggle />
							<ModeToggle />
							<DropdownMenu open={dropdownOpen} onOpenChange={setDropdownOpen}>
								<DropdownMenuTrigger asChild>
									<Avatar
										data-testid="admin-avatar-menu"
										aria-label={profile?.username ?? t("Admin.Admin")}
										className="ml-1 h-8 w-8 cursor-pointer border-foreground border-[1px]"
									>
										<AvatarFallback className="bg-muted text-foreground">
											<UserRound className="h-4 w-4" aria-hidden="true" />
										</AvatarFallback>
									</Avatar>
								</DropdownMenuTrigger>
								<DropdownMenuContent className="w-32">
									<DropdownMenuLabel className="break-all">
										{profile?.username ?? t("Admin.Admin")}
									</DropdownMenuLabel>
									<DropdownMenuSeparator />
									<DropdownMenuGroup>
										<DropdownMenuItem
											onClick={() => {
												setDropdownOpen(false);
												navigate("/admin/profile");
											}}
											className="cursor-pointer"
										>
											<div className="flex items-center gap-2 w-full">
												<UserRound />
												{t("Profile")}
											</div>
										</DropdownMenuItem>
										<DropdownMenuItem
											onClick={() => {
												setDropdownOpen(false);
												navigate("/admin/settings");
											}}
											className="cursor-pointer"
										>
											<div className="flex items-center gap-2 w-full">
												<Settings />
												{t("Settings")}
											</div>
										</DropdownMenuItem>
									</DropdownMenuGroup>
									<DropdownMenuSeparator />
									<DropdownMenuItem
										disabled={loggingOut}
										onSelect={(event) => {
											// 保持菜单打开，让退出中的状态与重试入口可见
											// Keep the menu open so the in-progress state and retry entry stay visible

											event.preventDefault();
											void logout();
										}}
										className="cursor-pointer"
									>
										{loggingOut ? (
											<Loader2 className="animate-spin" />
										) : (
											<LogOut />
										)}
										{loggingOut ? t("LoggingOut") : t("Logout")}
									</DropdownMenuItem>
								</DropdownMenuContent>
							</DropdownMenu>
						</div>
					</div>
				</section>
				<div className="flex mt-4 ml-4">
					<Overview />
				</div>
				<div className="flex mt-4 list-none">
					{pages.map((page) => (
						<NavigationMenuItem key={page.href}>
							<NzNavigationMenuLink
								asChild
								active={isNavActive(location.pathname, page.href)}
								className={navigationMenuTriggerStyle()}
							>
								<Link to={page.href}>{t(page.labelKey)}</Link>
							</NzNavigationMenuLink>
						</NavigationMenuItem>
					))}
				</div>
			</NavigationMenu>
		</header>
	) : (
		<header className="flex dark:bg-black/40 bg-muted border-b-[1px] px-4 h-16">
			<div className="flex max-w-max flex-1 items-center justify-center gap-2">
				<Drawer open={open} onOpenChange={setOpen}>
					<DrawerTrigger aria-label={t("Admin.ToggleMenu")} asChild>
						<IconButton icon="menu" variant="ghost" />
					</DrawerTrigger>
					<DrawerContent>
						<DrawerHeader className="text-left">
							<DrawerTitle>{t("NavigateTo")}</DrawerTitle>
							<DrawerDescription>
								{t("SelectAPageToNavigateTo")}
							</DrawerDescription>
						</DrawerHeader>
						<div className="grid gap-1 px-4">
							{pages.map((item) => (
								<Link
									key={item.href}
									to={item.href}
									className="py-1 text-sm"
									onClick={() => {
										setOpen(false);
									}}
								>
									{t(item.labelKey)}
								</Link>
							))}
						</div>
						<DrawerFooter>
							<DrawerClose asChild>
								<Button variant="outline">{t("Close")}</Button>
							</DrawerClose>
						</DrawerFooter>
					</DrawerContent>
				</Drawer>
			</div>
			<Link className="mx-2 my-2 inline-flex w-full items-center" to="/admin">
				{brand}
			</Link>
			<div className="ml-auto flex items-center gap-1">
				<a
					href="/"
					rel="noopener noreferrer"
					className="flex items-center text-nowrap gap-1 text-sm font-medium opacity-50 transition-opacity hover:opacity-100"
				>
					{t("BackToHome")}
				</a>
				<LanguageToggle />
				<ModeToggle />
				<DropdownMenu open={dropdownOpen} onOpenChange={setDropdownOpen}>
					<DropdownMenuTrigger asChild>
						<Avatar
							data-testid="admin-avatar-menu"
							aria-label={profile?.username ?? t("Admin.Admin")}
							className="ml-1 h-8 w-8 cursor-pointer border-foreground border-[1px]"
						>
							<AvatarFallback className="bg-muted text-foreground">
								<UserRound className="h-4 w-4" aria-hidden="true" />
							</AvatarFallback>
						</Avatar>
					</DropdownMenuTrigger>
					<DropdownMenuContent className="w-56">
						<DropdownMenuLabel>
							{profile?.username ?? t("Admin.Admin")}
						</DropdownMenuLabel>
						<DropdownMenuSeparator />
						<DropdownMenuGroup>
							<DropdownMenuItem
								onClick={() => {
									setDropdownOpen(false);
									navigate("/admin/profile");
								}}
								className="cursor-pointer"
							>
								<div className="flex items-center gap-2 w-full">
									<UserRound />
									{t("Profile")}
								</div>
							</DropdownMenuItem>
							<DropdownMenuItem
								onClick={() => {
									setDropdownOpen(false);
									navigate("/admin/settings");
								}}
								className="cursor-pointer"
							>
								<div className="flex items-center gap-2 w-full">
									<Settings />
									{t("Settings")}
								</div>
							</DropdownMenuItem>
						</DropdownMenuGroup>
						<DropdownMenuSeparator />
						<DropdownMenuItem
							disabled={loggingOut}
							onSelect={(event) => {
								// 保持菜单打开，让退出中的状态与重试入口可见
								// Keep the menu open so the in-progress state and retry entry stay visible

								event.preventDefault();
								void logout();
							}}
							className="cursor-pointer"
						>
							{loggingOut ? <Loader2 className="animate-spin" /> : <LogOut />}
							{loggingOut ? t("LoggingOut") : t("Logout")}
							<DropdownMenuShortcut>⇧⌘Q</DropdownMenuShortcut>
						</DropdownMenuItem>
					</DropdownMenuContent>
				</DropdownMenu>
			</div>
		</header>
	);
}

const useInterval = (callback: () => void, delay?: number | null) => {
	const savedCallback = useRef<() => void>(() => {});
	useEffect(() => {
		savedCallback.current = callback;
	});
	useEffect(() => {
		if (delay !== null) {
			const interval = setInterval(() => savedCallback.current(), delay || 0);
			return () => clearInterval(interval);
		}
		return undefined;
	}, [delay]);
};

function Overview() {
	const { t } = useAdminTranslation();
	const { profile } = useAuth();
	const timeOption = { ...DateTime.TIME_SIMPLE, hour12: true };
	const [timeString, setTimeString] = useState(
		DateTime.now().setLocale("en-US").toLocaleString(timeOption),
	);
	useInterval(() => {
		setTimeString(DateTime.now().setLocale("en-US").toLocaleString(timeOption));
	}, 1000);
	return (
		<section className="flex flex-col">
			<div className="flex items-center gap-1.5">
				<div className="flex gap-1.5 text-sm font-semibold">
					{t("Admin.Greeting", {
						name: profile?.username ?? t("Admin.Admin"),
					})}
				</div>
			</div>
			<div className="flex items-center gap-1.5">
				<p className="text-[13px] font-medium opacity-50">{t("CurrentTime")}</p>
				<p className="opacity-100 text-[13px] font-medium">{timeString}</p>
			</div>
		</section>
	);
}
