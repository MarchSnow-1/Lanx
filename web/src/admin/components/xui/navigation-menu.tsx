// 管理后台导航项样式：保留激活指示条，使用纯 CSS 淡入以避免引入额外动画库
// Admin navigation item styling: keep the active indicator, using a CSS-only fade to avoid an extra animation dependency

import type {
	NavigationMenuLinkProps,
	NavigationMenuTriggerProps,
} from "@radix-ui/react-navigation-menu";
import type React from "react";
import {
	NavigationMenuLink,
	NavigationMenuTrigger,
	navigationMenuTriggerStyle,
} from "../ui/navigation-menu";

export const NzNavigationMenuLink = (
	props: NavigationMenuLinkProps & React.RefAttributes<HTMLAnchorElement>,
) => {
	return (
		<div className="relative">
			<NavigationMenuLink
				{...props}
				className={`${navigationMenuTriggerStyle()} hover:bg-inherit data-[active]:bg-inherit transition-colors text-foreground/60 data-[active]:text-foreground hover:text-foreground/90`}
			/>
			{props.active && (
				<div className="absolute bottom-0 left-0 right-0 h-[2px] bg-black dark:bg-white" />
			)}
		</div>
	);
};

export const NzNavigationMenuTrigger = (
	props: Omit<
		NavigationMenuTriggerProps & React.RefAttributes<HTMLButtonElement>,
		"ref"
	> &
		React.RefAttributes<HTMLButtonElement>,
) => {
	return (
		<NavigationMenuTrigger
			{...props}
			className={`${navigationMenuTriggerStyle()} hover:bg-inherit data-[active]:bg-inherit transition-colors text-foreground/60 data-[active]:text-foreground hover:text-foreground/90`}
		/>
	);
};
