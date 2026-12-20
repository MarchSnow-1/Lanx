// Lanx 手写体矢量标志：使用 currentColor 自动适配亮色与暗色主题
// Lanx handwritten vector wordmark: uses currentColor to adapt seamlessly to light and dark themes

export function LanxLogo({ className = "h-7 w-auto" }: { className?: string }) {
	return (
		<svg
			xmlns="http://www.w3.org/2000/svg"
			viewBox="36 16 472 192"
			fill="none"
			role="img"
			aria-label="Lanx"
			className={className}
		>
			<path
				d="M 48 134 C 72 142, 108 114, 136 74 C 150 53, 152 34, 140 29 C 127 24, 112 42, 100 72 C 84 112, 72 152, 84 176 C 96 198, 132 192, 160 162"
				stroke="currentColor"
				strokeWidth="15"
				strokeLinecap="round"
				strokeLinejoin="round"
			/>
			<path
				d="M 232 122 C 224 104, 198 102, 180 116 C 160 132, 156 164, 174 179 C 191 193, 222 178, 236 142 C 240 132, 244 118, 246 112 C 239 140, 234 166, 239 178 C 244 190, 264 185, 282 154 C 292 136, 300 118, 304 110 C 298 136, 290 166, 287 182 C 296 148, 322 108, 348 110 C 372 112, 374 134, 364 156 C 352 182, 376 198, 404 182 C 426 169, 449 144, 476 112"
				stroke="currentColor"
				strokeWidth="15"
				strokeLinecap="round"
				strokeLinejoin="round"
			/>
			<path
				d="M 416 116 C 428 113, 437 127, 446 148 C 455 169, 464 184, 478 183 C 487 182, 492 175, 496 167"
				stroke="currentColor"
				strokeWidth="15"
				strokeLinecap="round"
				strokeLinejoin="round"
			/>
		</svg>
	);
}
