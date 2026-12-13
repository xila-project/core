#include <lvgl.h>
#include <src/core/lv_obj_draw_private.h>
#include <src/core/lv_refr_private.h>
#include <src/display/lv_display_private.h>
#include <src/draw/lv_draw_buf_private.h>
#include <src/draw/lv_draw_private.h>

/* Match the snapshot renderer's limit on dispatches with no progress. */
#define CAPTURE_MAX_STALLED_DISPATCHES 512U

/* The graphics lock protects these: one band renders at a time. */
static lv_draw_buf_malloc_cb_t buffer_allocate;
static bool buffer_allocation_failed;

/* LVGL drops a draw task when it cannot allocate the layer buffer, and still
 * completes the render. Record the failure to reject the incomplete band. */
static void * record_buffer_allocation(size_t size, lv_color_format_t format)
{
    void * buffer = buffer_allocate(size, format);
    if(buffer == NULL) buffer_allocation_failed = true;
    return buffer;
}

static uint32_t pending_tasks(const lv_layer_t * layer)
{
    uint32_t count = 0;
    for(; layer; layer = layer->next) {
        for(const lv_draw_task_t * task = layer->draw_task_head; task; task = task->next) {
            count++;
        }
    }
    return count;
}

/* Discard a failed render before the stack layer and its buffer go away. */
static void discard_tasks(lv_layer_t * layer)
{
    lv_draw_task_t * task = layer->draw_task_head;
    while(task) {
        lv_draw_task_t * next = task->next;
        if(task->type == LV_DRAW_TASK_TYPE_LAYER) {
            const lv_draw_image_dsc_t * image = task->draw_dsc;
            if(image->src) discard_tasks((lv_layer_t *)image->src);
        }
        lv_draw_cleanup_task(task);
        task = next;
    }
    layer->draw_task_head = NULL;
}

lv_result_t xila_capture_band(lv_obj_t * const * roots, uint32_t root_count,
                             int32_t first_row, uint32_t width, uint32_t rows,
                             lv_color_format_t format, void * data, uint32_t size)
{
    if(lv_draw_buf_align(data, format) != data) return LV_RESULT_INVALID;

    lv_draw_buf_t buffer;
    lv_result_t result = lv_draw_buf_init(&buffer, width, rows, format, LV_STRIDE_AUTO, data, size);
    if(result != LV_RESULT_OK) return result;
    lv_draw_buf_clear(&buffer, NULL);

    /* Keep display coordinates so clipping does not move gradients, text or images. */
    const lv_area_t area = {0, first_row, (int32_t)width - 1, first_row + (int32_t)rows - 1};
    lv_display_t * display = lv_obj_get_display(roots[0]);
    lv_display_t * previous_display = lv_refr_get_disp_refreshing();
    lv_layer_t * previous_layer = display->layer_head;
    lv_layer_t layer;
    lv_layer_init(&layer);
    layer.draw_buf = &buffer;
    layer.display = display;
    layer.buf_area = area;
    layer._clip_area = area;
    layer.phy_clip_area = area;
    layer.color_format = format;

    lv_draw_buf_handlers_t * handlers = lv_draw_buf_get_handlers();
    buffer_allocate = handlers->buf_malloc_cb;
    buffer_allocation_failed = false;
    handlers->buf_malloc_cb = record_buffer_allocation;

    lv_draw_unit_send_event(NULL, LV_EVENT_CHILD_CREATED, &layer);
    display->layer_head = &layer;
    lv_refr_set_disp_refreshing(display);
    for(uint32_t index = 0; index < root_count; index++) {
        lv_obj_redraw(&layer, roots[index]);
    }
    layer.all_tasks_added = true;

    uint32_t previous_count = pending_tasks(&layer);
    uint32_t stalled = 0;
    while(layer.draw_task_head) {
#if LV_USE_OS
        lv_draw_dispatch_wait_for_request();
#endif
        lv_draw_dispatch();
        uint32_t count = pending_tasks(&layer);
        if(count != previous_count) {
            previous_count = count;
            stalled = 0;
        }
        else if(++stalled > CAPTURE_MAX_STALLED_DISPATCHES) {
            lv_draw_wait_for_finish();
            discard_tasks(&layer);
            result = LV_RESULT_INVALID;
            break;
        }
    }

    handlers->buf_malloc_cb = buffer_allocate;
    if(buffer_allocation_failed) result = LV_RESULT_INVALID;
    display->layer_head = previous_layer;
    lv_refr_set_disp_refreshing(previous_display);
    if(result == LV_RESULT_OK) lv_draw_unit_send_event(NULL, LV_EVENT_SCREEN_LOAD_START, &layer);
    lv_draw_unit_send_event(NULL, LV_EVENT_CHILD_DELETED, &layer);
    return result;
}
