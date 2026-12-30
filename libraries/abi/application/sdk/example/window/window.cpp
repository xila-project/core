// A window with a button that counts its clicks.
#include <xila/graphics.h>

namespace {

class Counter {
  public:
    // Exceptions are off, so `run` reports the failure of a call.
    int run() {
        if (xila_graphics_window_create(&window) != 0 ||
            xila_graphics_window_set_caption(window, "Counter", 0) != 0 ||
            xila_graphics_object_set_flex_flow(window, XILA_GRAPHICS_FLEX_FLOW_COLUMN) != 0 ||
            xila_graphics_button_create(window, &button) != 0 ||
            xila_graphics_label_create(button, &caption) != 0 ||
            xila_graphics_label_set_text(caption, "Count") != 0 ||
            xila_graphics_label_create(window, &count) != 0 || !show())
            return 1;
        for (;;) {
            XilaGraphicsEventRecord event;
            uint32_t size;
            if (xila_graphics_window_wait_event(window, UINT32_MAX) != 0 ||
                xila_graphics_window_pop_event(window, XILA_GRAPHICS_EVENT_RECORD_VERSION,
                                               reinterpret_cast<uint8_t *>(&event), sizeof(event),
                                               &size) != 0)
                return 1;
            if (event.kind == XILA_GRAPHICS_EVENT_CLOSE_REQUESTED)
                return 0;
            if (event.kind == XILA_GRAPHICS_EVENT_CODE_CLICKED && event.target == button) {
                ++clicks;
                if (!show())
                    return 1;
            }
        }
    }

  private:
    // The C++ standard library is not necessary for a number.
    bool show() {
        char text[11] = {};
        char *digit = text + sizeof(text) - 1;
        unsigned number = clicks;
        do
            *--digit = static_cast<char>('0' + number % 10);
        while ((number /= 10) != 0);
        return xila_graphics_label_set_text(count, digit) == 0;
    }

    XilaGraphicsObjectHandle window = 0, button = 0, caption = 0, count = 0;
    unsigned clicks = 0;
};

} // namespace

int main() { return Counter{}.run(); }
