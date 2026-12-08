<script lang="ts" generics="T extends string">
	import * as Select from '#lib/components/ui/select/index.js';

	/**
	 * A form field choosing one of `items`, submitted as `name`. `id` is the
	 * trigger's, for a label's `for`. An item with the empty value is shown
	 * while nothing is chosen.
	 */
	let {
		id,
		name,
		items,
		value = $bindable(),
		disabled = false,
		required = false,
		class: className
	}: {
		id: string;
		name: string;
		items: { value: T; label: string }[];
		value?: T | undefined;
		disabled?: boolean;
		required?: boolean;
		class?: string;
	} = $props();

	const placeholder = $derived(items.find((item) => item.value === '')?.label);
</script>

<Select.Root
	type="single"
	{name}
	{items}
	{disabled}
	{required}
	bind:value={() => value ?? '', (chosen) => (value = chosen as T)}
>
	<Select.Trigger {id} class={className}>
		<Select.Value {placeholder} />
	</Select.Trigger>
	<Select.Content>
		<Select.Group>
			{#each items as item (item.value)}
				<Select.Item value={item.value} label={item.label} />
			{/each}
		</Select.Group>
	</Select.Content>
</Select.Root>
