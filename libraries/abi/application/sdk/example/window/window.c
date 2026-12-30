/* A window with a button that counts its clicks. */
#include <xila/graphics.h>

/* `snprintf` can do this too, but it adds 17 to 20 KB to a WebAssembly module. */
static int32_t show(XilaGraphicsObjectHandle label, unsigned number) {
    char text[11];
    char *digit = &text[sizeof(text) - 1];
    *digit = '\0';
    do
        *--digit = (char)('0' + number % 10);
    while ((number /= 10) != 0);
    return xila_graphics_label_set_text(label, digit);
}

int main(void) {
    XilaGraphicsObjectHandle window, button, caption, count;
    if (xila_graphics_window_create(&window) != 0 ||
        xila_graphics_window_set_caption(window, "Counter", 0) != 0 ||
        xila_graphics_object_set_flex_flow(window, XILA_GRAPHICS_FLEX_FLOW_COLUMN) != 0 ||
        xila_graphics_button_create(window, &button) != 0 ||
        xila_graphics_label_create(button, &caption) != 0 ||
        xila_graphics_label_set_text(caption, "Count") != 0 ||
        xila_graphics_label_create(window, &count) != 0 || show(count, 0) != 0)
        return 1;

    unsigned clicks = 0;
    for (;;) {
        XilaGraphicsEventRecord event;
        uint32_t size;
        if (xila_graphics_window_wait_event(window, UINT32_MAX) != 0)
            return 1;
        if (xila_graphics_window_pop_event(window, XILA_GRAPHICS_EVENT_RECORD_VERSION,
                                           (uint8_t *)&event, sizeof(event), &size) != 0)
            return 1;
        if (event.kind == XILA_GRAPHICS_EVENT_CLOSE_REQUESTED)
            return 0;
        if (event.kind == XILA_GRAPHICS_EVENT_CODE_CLICKED && event.target == button &&
            show(count, ++clicks) != 0)
            return 1;
    }
}
