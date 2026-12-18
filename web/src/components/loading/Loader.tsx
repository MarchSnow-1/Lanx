// 移植并适配自 NezhaDash 的加载动画组件，用于前台异步加载状态
//
// Loader animation component ported and adapted from NezhaDash for asynchronous loading states

const bars = Array.from({ length: 8 }, (_, index) => ({
	id: `hamster-bar-${index + 1}`,
}));

export const Loader = ({ visible }: { visible: boolean }) => {
	return (
		<div className="hamster-loading-wrapper" data-visible={visible}>
			<div className="hamster-spinner">
				{bars.map((bar) => (
					<div className="hamster-loading-bar" key={bar.id} />
				))}
			</div>
		</div>
	);
};
