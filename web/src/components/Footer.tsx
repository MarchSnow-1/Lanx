// 页脚展示左侧开源仓库与版本入口以及右侧快捷键提示
// Footer shows the open-source repository and version links on the left and the shortcut hint on the right

import { useAuthStatus } from "@/lib/auth";
import { useTranslations } from "@/lib/use-translations";

const REPOSITORY_URL = "https://github.com/MarchSnow-1/Lanx";
const baseTextStyles =
	"text-[13px] font-light tracking-tight text-neutral-600/50 dark:text-neutral-300/50";
const LANX_VERSION =
	typeof __LANX_VERSION__ === "string" && __LANX_VERSION__.length > 0
		? __LANX_VERSION__
		: "0.1.0";

type FooterLinkProps = {
	href: string;
	children: React.ReactNode;
};

const FooterLink = ({ href, children }: FooterLinkProps) => (
	<a
		href={href}
		target="_blank"
		className="cursor-pointer font-normal underline decoration-2 decoration-yellow-500 underline-offset-2 transition-colors hover:decoration-yellow-600 dark:decoration-yellow-500/60 dark:hover:decoration-yellow-500/80"
		rel="noreferrer"
	>
		{children}
	</a>
);

export default function Footer() {
	const t = useTranslations("Footer");
	const authenticated = useAuthStatus() === "authenticated";
	return (
		<footer className="mx-auto flex w-full max-w-5xl items-center justify-between">
			<p className={`mt-3 flex items-center gap-1 ${baseTextStyles}`}>
				<span>{authenticated ? `Lanx v${LANX_VERSION} -` : "Lanx -"}</span>
				<FooterLink href={REPOSITORY_URL}>{t("a_303-585_GitHub")}</FooterLink>
			</p>
			<p className={`mt-1 ${baseTextStyles}`}>
				<kbd className="pointer-events-none mx-1 inline-flex h-4 select-none items-center gap-1 rounded border bg-muted px-1.5 font-medium font-mono text-[10px] text-muted-foreground opacity-100">
					Ctrl K
				</kbd>
			</p>
		</footer>
	);
}
