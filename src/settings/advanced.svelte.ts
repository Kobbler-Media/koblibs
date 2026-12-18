const KEY = 'kob.settings.advanced';

class AdvancedView {
	on = $state(typeof localStorage !== 'undefined' && localStorage.getItem(KEY) === '1');

	set(v: boolean) {
		this.on = v;
		try {
			localStorage.setItem(KEY, v ? '1' : '0');
		} catch {
			// Private mode: the switch still works for this visit.
		}
	}
}

export const advanced = new AdvancedView();
