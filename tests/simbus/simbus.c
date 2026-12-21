// SPDX-License-Identifier: GPL-2.0-only
// SPDX-FileCopyrightText: 2026 Curtis Galloway
/*
 * Test only, never installed in the image: a GPIO chip whose line 6 is a
 * simulated CEC bus. Used by boot_test.py.
 *
 *   echo 4f821000 > /sys/kernel/debug/simbus/send    plays one frame
 *   cat /sys/kernel/debug/simbus/driven_low          times the user of the
 *                                                    line pulled it low
 */
#include <linux/debugfs.h>
#include <linux/gpio/driver.h>
#include <linux/hex.h>
#include <linux/hrtimer.h>
#include <linux/interrupt.h>
#include <linux/irq_sim.h>
#include <linux/irqdomain.h>
#include <linux/module.h>
#include <linux/platform_device.h>

#define LINE		6
#define MAX_BYTES	16
#define MAX_EDGES	(2 + MAX_BYTES * 20)

struct simbus {
	struct gpio_chip gc;
	struct irq_domain *domain;
	struct hrtimer timer;
	struct dentry *dir;
	bool level;			/* the bus, as other devices leave it */
	u32 driven_low;
	unsigned int next, count;
	u16 usecs[MAX_EDGES];		/* how long each level lasts, low first */
};

static int simbus_get(struct gpio_chip *gc, unsigned int offset)
{
	struct simbus *bus = gpiochip_get_data(gc);

	return offset == LINE ? READ_ONCE(bus->level) : 1;
}

static int simbus_set(struct gpio_chip *gc, unsigned int offset, int value)
{
	struct simbus *bus = gpiochip_get_data(gc);

	if (offset == LINE && !value)
		bus->driven_low++;
	return 0;
}

static int simbus_input(struct gpio_chip *gc, unsigned int offset)
{
	return 0;
}

static int simbus_output(struct gpio_chip *gc, unsigned int offset, int value)
{
	return simbus_set(gc, offset, value);
}

static int simbus_to_irq(struct gpio_chip *gc, unsigned int offset)
{
	struct simbus *bus = gpiochip_get_data(gc);

	return irq_create_mapping(bus->domain, offset);
}

static void simbus_drive(struct simbus *bus, bool level)
{
	WRITE_ONCE(bus->level, level);
	irq_set_irqchip_state(irq_find_mapping(bus->domain, LINE),
			      IRQCHIP_STATE_PENDING, true);
}

static enum hrtimer_restart simbus_timer(struct hrtimer *timer)
{
	struct simbus *bus = container_of(timer, struct simbus, timer);
	unsigned int i = bus->next++;

	if (i >= bus->count)
		return HRTIMER_NORESTART;
	simbus_drive(bus, i & 1);
	hrtimer_add_expires_ns(timer, bus->usecs[i] * NSEC_PER_USEC);
	return HRTIMER_RESTART;
}

static void simbus_pulse(struct simbus *bus, u16 low, u16 total)
{
	bus->usecs[bus->count++] = low;
	bus->usecs[bus->count++] = total - low;
}

static void simbus_bit(struct simbus *bus, bool bit)
{
	simbus_pulse(bus, bit ? 600 : 1500, 2400);
}

static ssize_t simbus_send(struct file *file, const char __user *buf,
			   size_t size, loff_t *ppos)
{
	struct simbus *bus = file->private_data;
	char hex[2 * MAX_BYTES + 1] = {};
	u8 msg[MAX_BYTES];
	int len, i, b;

	if (size > sizeof(hex) || copy_from_user(hex, buf, size))
		return -EINVAL;
	len = strcspn(hex, "\n") / 2;
	if (!len || hex2bin(msg, hex, len))
		return -EINVAL;
	hrtimer_cancel(&bus->timer);
	bus->next = 0;
	bus->count = 0;
	simbus_pulse(bus, 3700, 4500);
	for (i = 0; i < len; i++) {
		for (b = 7; b >= 0; b--)
			simbus_bit(bus, msg[i] >> b & 1);
		simbus_bit(bus, i == len - 1);			/* EOM */
		simbus_bit(bus, (msg[0] & 0xf) == 0xf);		/* ACK */
	}
	hrtimer_start(&bus->timer, ms_to_ktime(1), HRTIMER_MODE_REL);
	return size;
}

static const struct file_operations simbus_send_fops = {
	.owner = THIS_MODULE,
	.open = simple_open,
	.write = simbus_send,
};

static int simbus_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct simbus *bus = devm_kzalloc(dev, sizeof(*bus), GFP_KERNEL);

	if (!bus)
		return -ENOMEM;
	bus->level = true;
	bus->domain = devm_irq_domain_create_sim(dev, dev_fwnode(dev), 16);
	if (IS_ERR(bus->domain))
		return PTR_ERR(bus->domain);
	hrtimer_setup(&bus->timer, simbus_timer, CLOCK_MONOTONIC, HRTIMER_MODE_REL);
	bus->gc = (struct gpio_chip) {
		.label = "simbus", .parent = dev, .owner = THIS_MODULE,
		.base = -1, .ngpio = 16, .get = simbus_get, .set = simbus_set,
		.direction_input = simbus_input,
		.direction_output = simbus_output, .to_irq = simbus_to_irq,
	};
	bus->dir = debugfs_create_dir("simbus", NULL);
	debugfs_create_file("send", 0200, bus->dir, bus, &simbus_send_fops);
	debugfs_create_u32("driven_low", 0400, bus->dir, &bus->driven_low);
	return devm_gpiochip_add_data(dev, &bus->gc, bus);
}

static const struct of_device_id simbus_match[] = {
	{ .compatible = "test,simbus" },
	{}
};
MODULE_DEVICE_TABLE(of, simbus_match);

static struct platform_driver simbus_driver = {
	.probe = simbus_probe,
	.driver = {
		.name = "simbus",
		.of_match_table = simbus_match,
		.suppress_bind_attrs = true,
	},
};
builtin_platform_driver(simbus_driver);

MODULE_DESCRIPTION("Simulated CEC bus for tests");
MODULE_LICENSE("GPL");
